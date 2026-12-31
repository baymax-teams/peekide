/** 编辑区里开着的文件按项目记住：在同一个窗口换走再换回来、重开应用时照原样打开。 */
import { rpc } from '@/api/client';
import type { FileId, OpenTabs, ProjectInfo } from '@/api/contract';
import { services } from '@/services';
import { useLayout } from '@/state/layout';
import type { EditorTab } from '@/state/layout';
import { keepPerProject, plainRoot, useProject } from '@/state/project';
import { getSettings } from '@/state/settings';
import { panelId } from '@/state/viewMode';
import { useEditorStatusStore } from './toolWindowContext';

/** 一次恢复太多会拖慢打开项目。 */
const LIMIT = 30;

/** 正在离开或进入项目：标签会先全部关掉，不能把“一个都没有”记下来。 */
let held = true;

const isFile = (e: EditorTab) => e.id.startsWith('file:') && !e.props.rev && !e.props.external;

export function currentTabs(): OpenTabs {
  const { editors, activeEditor } = useLayout.getState();
  const { status } = useEditorStatusStore.getState();
  const files = editors.filter(isFile).slice(-LIMIT);
  return {
    files: files.map((e) => {
      const { root, path } = e.props.file as FileId;
      const at = status[e.id];
      return { root, path, ...(at?.line ? { line: at.line - 1, column: (at.column ?? 1) - 1 } : null) };
    }),
    active: Math.max(0, files.findIndex((e) => e.id === activeEditor)),
  };
}

let last = '';
async function save() {
  const project = useProject.getState().project;
  if (held || !project || panelId) return;
  const tabs = currentTabs();
  const key = project.id + JSON.stringify(tabs);
  if (key === last) return;
  last = key;
  await rpc('project.setTabs', { project: project.id, tabs }).catch(() => {});
}

/** 离开之前调用：先记下现在的样子，之后的变化不再记。返回的函数用于留下来时恢复记录。 */
export async function holdTabs(): Promise<() => void> {
  await save();
  held = true;
  return () => void (held = false);
}

/** 从后台换回来，标签都还在：接着记录就行。 */
export const releaseTabs = () => void (held = false);

/** 留在后台的编辑区。重新显示时编辑器是新建的，光标要自己带回去。 */
type Area = Pick<ReturnType<typeof useLayout.getState>, 'visible' | 'maximized' | 'yielded' | 'editors' | 'activeEditor' | 'gitTabs' | 'activeGitTab' | 'commitTab'>;
const areas = new Map<string, Area>();
let turn = 0;
keepPerProject<{ project: string; area: Area }>({
  take: (project) => {
    const { visible, maximized, yielded, editors, activeEditor, gitTabs, activeGitTab, commitTab } = useLayout.getState();
    const { status } = useEditorStatusStore.getState();
    const here = (e: EditorTab): EditorTab => {
      const at = status[e.id];
      return at?.line && 'go' in e.props ? { ...e, props: { ...e.props, go: { line: at.line - 1, column: (at.column ?? 1) - 1, request: `back:${++turn}` } } } : e;
    };
    const area = { visible, maximized, yielded, editors: editors.map(here), activeEditor, gitTabs, activeGitTab, commitTab };
    areas.set(project, area);
    return { project, area };
  },
  put: ({ project, area }) => {
    areas.delete(project);
    useLayout.setState(area);
  },
  drop: ({ project, area }) => {
    areas.delete(project);
    // 该问的之前都问过了，这里只是释放。
    for (const e of area.editors) void e.beforeClose?.();
  },
});
/** 关掉留在后台的项目之前：有没存下来的编辑就问。 */
export async function mayDropTabs(project: string): Promise<boolean> {
  for (const e of areas.get(project)?.editors ?? [])
    if (e.mayClose && !(await e.mayClose())) {
      keepParkedTabs();
      return false;
    }
  return true;
}
/** 问过之后又决定都留下：前面同意放弃的编辑恢复自动保存，下次关闭重新问。 */
export const keepParkedTabs = () => areas.forEach((a) => a.editors.forEach((e) => e.onStay?.()));

/** 进入项目后调用。打不开的跳过，不为此打扰用户。 */
export async function restoreTabs(p: ProjectInfo) {
  try {
    if (panelId || !getSettings().appearance.restoreTabs) return;
    const t = await rpc('project.tabs', { project: p.id });
    // 这期间用户可能又换了项目，或者已经打开了别的文件。
    if (useProject.getState().project?.id !== p.id || useLayout.getState().editors.length) return;
    const roots = new Set([...p.roots, plainRoot(p)]);
    const open = (i: number) => {
      const f = t.files[i];
      if (f && roots.has(f.root)) services.openFile({ ref: { kind: 'worktree', root: f.root, path: f.path }, line: f.line, column: f.column });
    };
    t.files.forEach((_, i) => open(i));
    if (t.active < t.files.length - 1) open(t.active);
  } catch {
    // 记录坏了就当没有。
  } finally {
    held = false;
  }
}

export function initTabs() {
  let timer: ReturnType<typeof setTimeout>;
  const later = () => {
    clearTimeout(timer);
    timer = setTimeout(() => void save(), 1000);
  };
  useLayout.subscribe((s, prev) => (s.editors !== prev.editors || s.activeEditor !== prev.activeEditor) && later());
  useEditorStatusStore.subscribe(later);
}
