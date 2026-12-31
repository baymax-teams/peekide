/** 语言服务器的状态，以及编辑器问它之前要准备的参数。 */
import type { EditorState } from '@codemirror/state';
import { create } from 'zustand';
import { on, rpc } from '@/api/client';
import type { FileId, LangPlace, LangServer, LangStatus, OwnLangServer } from '@/api/contract';
import { tr } from '@/i18n';
import { declaredServer, declaredServerOf } from '@/state/extensions';
import { notify, notifyError } from '@/state/notifications';
import { currentProject, keepStore, useProject } from '@/state/project';
import { settled } from '@/state/settled';
import { runTask } from '@/state/tasks';

/** all：每一种都查过装没装；否则没打开的那些 found 为空只表示没查。 */
export const useLang = create<{ servers: LangStatus[]; loaded: boolean; all: boolean }>(() => ({ servers: [], loaded: false, all: false }));
keepStore(useLang);

const FILES: [RegExp, OwnLangServer][] = [
  [/\.java$/i, 'java'],
  [/\.[cm]?[jt]sx?$/i, 'typescript'],
  [/\.pyi?$/i, 'python'],
  [/\.go$/i, 'go'],
  [/\.rs$/i, 'rust'],
];
const own = (path: string) => FILES.find(([re]) => re.test(path))?.[1];
export const serverOf = (path: string): LangServer | null => own(path) ?? declaredServerOf(path) ?? null;
export const statusOf = (path: string) => {
  const s = serverOf(path);
  return s ? useLang.getState().servers.find((x) => x.server === s) : undefined;
};
/** 打开了服务器、又同意在这个项目里使用的语言，值得去问一次。 */
export const served = (path: string) => {
  const s = statusOf(path);
  return !!s?.enabled && s.state !== 'ask' && s.state !== 'denied';
};
/** 太大的文件不问：每次输入都要把全文交过去。 */
export const MAX_DOC = 1_000_000;

export const allowServer = (s: LangStatus, allow: boolean): Promise<void> => rpc('lang.allow', { project: currentProject().id, server: s.server, allow }).then(() => {}, (e) => void notifyError(languageName(s.server), e));

const asked = new Set<string>();
/** 在别的项目里打开过的语言，第一次在这个项目里用到时问一声。 */
export function askConsent(path: string) {
  const s = statusOf(path);
  const project = useProject.getState().project;
  if (s?.state !== 'ask' || !project) return;
  const key = `${project.id}:${s.server}`;
  if (asked.has(key)) return;
  asked.add(key);
  notify({
    key: `lang.ask:${s.server}`,
    title: tr(`Use ${s.program} in “${project.name}”?`, `在“${project.name}”中使用 ${s.program}？`),
    content: tr('It can run programs and build scripts that come with the project. Allow it only for projects you trust.', '它会运行项目自带的程序和构建脚本，只应对信任的项目允许。'),
    actions: [
      { text: tr('Use It', '使用'), run: () => allowServer(s, true) },
      { text: tr('Not in This Project', '此项目不用'), run: () => allowServer(s, false) },
    ],
  });
}

/** 内置的推断认得的语言，比有服务器的多一种 Kotlin。 */
export const inferable = (path: string) => !!own(path) || /\.kts?$/i.test(path);

export function placeAt(file: FileId, state: EditorState, pos: number): LangPlace {
  const l = state.doc.lineAt(pos);
  return { project: currentProject().id, file: { root: file.root, path: file.path }, text: state.doc.toString(), line: l.number - 1, column: pos - l.from };
}

let turn = 0;
/** 设置页开着的时候要知道每一种装没装。 */
let full = false;
export const watchAll = (on: boolean) => void (full = on);
export async function reloadLang() {
  const project = useProject.getState().project?.id;
  if (!project) return useLang.setState({ servers: [], loaded: false, all: false });
  const mine = ++turn;
  const all = full;
  const servers = await rpc('lang.status', { project, all }).catch(() => null);
  if (servers && mine === turn && useProject.getState().project?.id === project) useLang.setState({ servers, loaded: true, all });
}

const NAMES: Record<string, string> = { java: 'Java', typescript: 'JavaScript / TypeScript', python: 'Python', go: 'Go', rust: 'Rust' };
export const languageName = (s: LangServer) => NAMES[s] ?? declaredServer(s)?.name ?? s;

export async function installServer(s: LangStatus): Promise<boolean> {
  try {
    await runTask(tr(`Installing ${s.program}…`, `正在安装 ${s.program}…`), (taskId) => rpc('lang.install', { server: s.server, taskId }));
    return true;
  } catch (e) {
    notifyError(tr(`Cannot Install ${s.program}`, `无法安装 ${s.program}`), e);
    return false;
  }
}

export function initLang() {
  // 进度变化很频繁，合在一起读；建索引时一直有，不能只等它停。
  const later = settled(reloadLang, 80, 500);
  on('lang.changed', (e) => {
    if (!e.project || e.project === useProject.getState().project?.id) later();
  });
  let last: string | undefined;
  const follow = () => {
    const id = useProject.getState().project?.id;
    if (id === last) return;
    last = id;
    useLang.setState({ servers: [], loaded: false, all: false });
    void reloadLang();
  };
  useProject.subscribe(follow);
  follow();
}
