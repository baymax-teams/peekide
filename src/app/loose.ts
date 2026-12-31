/** 从文件管理器、其他工具打开的文件：属于当前项目就开在这里，否则进单文件窗口。 */
import { create } from 'zustand';
import { isTauri, rpc } from '@/api/client';
import type { FileId } from '@/api/contract';
import { hostLink } from '@/host';
import type { HostFile } from '@/host';
import { tr } from '@/i18n';
import { services } from '@/services';
import { closeEditors, useLayout } from '@/state/layout';
import type { EditorTab } from '@/state/layout';
import { parkedProjects, plainRoot, useProject } from '@/state/project';
import { getSettings, patchSettings, setUiState, useSettingsStore } from '@/state/settings';
import { isWindows } from '@/platform';
import { confirm } from '@/ui';
import { joinPath, samePath } from './paths';
import { openProjectPath } from './projects';
import { useEditorStatusStore } from './toolWindowContext';
import { closeWindow } from './window';

/** 行列从 1 起。 */
export interface FileAt {
  path: string;
  line?: number;
  column?: number;
  /** 看改动而不是文件本身；path 是目录时为它下面的全部改动。 */
  review?: 'changes' | 'round';
}

const params = typeof location === 'undefined' ? new URLSearchParams() : new URLSearchParams(location.search);
/** 本窗口是单文件窗口：没有项目，只有编辑器。换成打开项目之后不再是。 */
export const useLoose = create<{ on: boolean }>(() => ({ on: params.has('files') }));

const invoke = async <T>(cmd: string, args?: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke<T>(cmd, args);

const slashes = (p: string) => p.replace(/\\/g, '/');
/** 绝对路径换成“根 + 相对路径”。不属于当前项目时，以所在目录为根。 */
export function toFileId(path: string): FileId {
  const { project } = useProject.getState();
  const roots = project ? [...project.roots, plainRoot(project)].filter((r) => r !== null).sort((a, b) => b.length - a.length) : [];
  const p = slashes(path);
  for (const r of roots) {
    const base = slashes(r).replace(/\/$/, '');
    if (samePath(p.slice(0, base.length), base) && p[base.length] === '/') return { root: r, path: p.slice(base.length + 1) };
  }
  const at = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  // 根目录下的文件要留着分隔符：`C:` 与 `C:\` 不是一回事。
  const dir = path.slice(0, at);
  return { root: /^([A-Za-z]:)?$/.test(dir) ? path.slice(0, at + 1) : dir, path: path.slice(at + 1) };
}

const openAt = (f: FileAt) => services.openFile({ ref: { kind: 'worktree', ...toFileId(f.path) }, line: f.line === undefined ? undefined : f.line - 1, column: f.column === undefined ? undefined : f.column - 1 });

function show(f: FileAt) {
  const { project } = useProject.getState();
  // 还没有打开成项目（没通过信任询问、不是仓库）时没有改动可看。
  if (!f.review || !project?.roots.length) return f.review && project ? undefined : openAt(f);
  const id = [...project.roots, project.path].some((r) => samePath(r, f.path)) ? undefined : toFileId(f.path);
  void services.showChanges({ round: f.review === 'round', within: id && project.roots.includes(id.root) ? id : undefined, line: f.line === undefined ? undefined : f.line - 1 }).catch(() => {});
}

export const fileOf = (e: EditorTab): FileId | undefined => (e.props as { file?: FileId }).file;
const pathOf = (f: FileId) => joinPath(f.root, f.path);

/** 单文件窗口按设置处理新来的文件。 */
async function receive(files: FileAt[]) {
  if (!files.length) return;
  if (!useLoose.getState().on) {
    for (const f of files) {
      // 属于留在后台的项目：先换过去，别的功能（改动、跳转）才对得上。
      const owner = belongs(f.path) ? undefined : parkedProjects().find((p) => within(f.path, p.path));
      if (owner) await openProjectPath(owner.path, 'this');
      show(f);
    }
    return;
  }
  let how = getSettings().appearance.openFilesIn;
  if (how !== 'file') {
    const project = await rpc('project.enclosing', { path: files[0].path }).catch(() => null);
    if (project) {
      if (how === 'ask') {
        const r = await confirm({
          title: tr(`Open “${files[0].path.split(/[\\/]/).pop()}”`, `打开“${files[0].path.split(/[\\/]/).pop()}”`),
          message: tr(`It belongs to the project “${project.name}”.`, `它属于项目“${project.name}”。`),
          okText: tr('Only the File', '只看这个文件'),
          extra: tr('Open the Project', '打开项目'),
          doNotAsk: { text: tr('Remember my choice', '记住我的选择'), onRemember: (id) => void patchSettings({ appearance: { openFilesIn: id === 'extra' ? 'project' : 'file' } }) },
        });
        if (!r) return void (useLayout.getState().editors.length || closeWindow());
        how = r === 'extra' ? 'project' : 'file';
      }
      if (how === 'project' && (await switchToProject(project.path, files))) return;
    }
  }
  files.forEach(show);
}

/** 正在换成工程：标签会先全部关掉，这时不能把窗口也关了。 */
let switching = false;

/** 换成打开工程，已经打开的文件与光标位置带过去。用户没有同意、或打开失败时留在原处。 */
export async function switchToProject(path: string, more: FileAt[] = []): Promise<boolean> {
  if (switching) return false;
  switching = true;
  try {
    return await replaceWithProject(path, more);
  } finally {
    switching = false;
  }
}

async function replaceWithProject(path: string, more: FileAt[]): Promise<boolean> {
  const { editors, activeEditor } = useLayout.getState();
  const now = editors.flatMap((e): FileAt[] => {
    const f = fileOf(e);
    return f ? [{ path: pathOf(f), ...(e.id === activeEditor ? caret() : null) }] : [];
  });
  // 当前的放最后，打开后停在它上面。
  const active = editors.findIndex((e) => e.id === activeEditor);
  if (active >= 0 && now[active]) now.push(...now.splice(active, 1));
  const files = [...now, ...more];
  if (!(await closeEditors(editors.map((e) => e.id)))) return false;
  useLoose.setState({ on: false });
  const opened = await openProjectPath(path, 'this');
  if (opened && useProject.getState().project) files.forEach(show);
  else if (opened) {
    // 它在另一个窗口里开着：文件交过去，这个窗口没有用处了。
    await invoke('open_files', { files });
    await closeWindow();
  } else {
    useLoose.setState({ on: true });
    files.forEach(show);
  }
  return opened;
}

function caret(): Pick<FileAt, 'line' | 'column'> {
  const s = useEditorStatusStore.getState().status[useLayout.getState().activeEditor ?? ''];
  return s?.line ? { line: s.line, column: s.column } : {};
}

/** 拖进来的文件：外壳按同一套规则分派。 */
export const openOutside = (paths: string[]) => (isTauri ? invoke('open_files', { files: paths.map((path) => ({ path })) }) : receive(paths.map((path) => ({ path }))));

async function take() {
  if (isTauri) await receive(await invoke<FileAt[]>('take_files'));
}

const within = (path: string, dir: string) => {
  const base = slashes(dir).replace(/\/$/, '');
  return samePath(slashes(path).slice(0, base.length + 1), `${base}/`);
};
/** 在正在看的项目里。 */
const belongs = (path: string) => {
  const { project } = useProject.getState();
  return !!project && [project.path, ...project.roots].some((r) => within(path, r));
};
let turn: Promise<unknown> = Promise.resolve();
/** 提供页面的程序要求打开的文件：当前项目里有就直接打开，否则先换到它的项目。一个一个来，换项目时可能要问用户。 */
const openFromHost = (f: HostFile) => (turn = turn.then(async () => {
  const { path, line } = f;
  if (path === undefined) return openProjectPath(f.project, 'this');
  if (!belongs(path)) await openProjectPath(f.project, 'this');
  if (belongs(path)) openAt({ path, line });
}).catch(() => {}));

/** 窗口可以打开文件之后调用：取走启动时带来的，以后有新的再取。 */
export async function initOutside() {
  hostLink().onOpen?.((f) => void openFromHost(f));
  if (isTauri) await (await import('@tauri-apps/api/event')).listen('open-files', () => void take(), { target: (await import('@tauri-apps/api/window')).getCurrentWindow().label });
  if (isTauri) await (await import('@tauri-apps/api/event')).listen<string>('show-project', (e) => void openProjectPath(e.payload, 'this'), { target: (await import('@tauri-apps/api/window')).getCurrentWindow().label });
  await take();
  // 改了“打开方式”的开关就更新系统里的登记。
  if (isTauri && isWindows) useSettingsStore.subscribe((s, p) => { const [a, b] = [s.settings?.appearance, p.settings?.appearance]; if (a && b && (a.openWith !== b.openWith || a.folderMenu !== b.folderMenu || a.commandLine !== b.commandLine)) void invoke('sync_shell_menu'); });
  // 浏览器开发模式：?files=路径（可重复）。
  if (!isTauri) await receive(params.getAll('files').filter(Boolean).map((v) => { const m = /^(.+?)(?::(\d+))?(?::(\d+))?$/.exec(v)!; return { path: m[1], line: m[2] ? +m[2] : undefined, column: m[3] ? +m[3] : undefined }; }));
  if (!useLoose.getState().on) return;
  if (isTauri) void rememberBounds();
  // 最后一个标签关掉，窗口也就没用了。
  useLayout.subscribe((s, p) => {
    if (useLoose.getState().on && !switching && p.editors.length && !s.editors.length) void closeWindow();
  });
}

async function rememberBounds() {
  const w = (await import('@tauri-apps/api/window')).getCurrentWindow();
  let timer: ReturnType<typeof setTimeout>;
  const save = () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      if (!useLoose.getState().on || (await w.isMaximized()) || (await w.isMinimized())) return;
      const scale = await w.scaleFactor();
      const [p, s] = [(await w.outerPosition()).toLogical(scale), (await w.innerSize()).toLogical(scale)];
      setUiState('layout.window.files', { x: Math.round(p.x), y: Math.round(p.y), w: Math.round(s.width), h: Math.round(s.height) });
    }, 400);
  };
  await w.onMoved(save);
  await w.onResized(save);
}
