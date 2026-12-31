/**
 * 窗口布局：各侧的工具窗口、底部 Git 工具窗口的标签、中央编辑区标签。
 * 没有打开任何编辑器标签时，底部的工具窗口自动占满中央区域。
 */
import type { ComponentType } from 'react';
import { create } from 'zustand';
import { useProject } from './project';
import { setUiState, getSettings } from './settings';
import { eachToolWindow, getToolWindow } from './toolWindows';
import { isDocked, panelId, sameSlot, viewModeOf, windowHost } from './viewMode';

/** 登记在 `state/toolWindows` 中的窗口。 */
export type ToolWindowId = string;

/** 编辑区标签：差异、文件、合并等。 */
export interface EditorTab {
  /** 相同 id 再次打开时激活已有标签并更新 props。 */
  id: string;
  title: string;
  icon?: string;
  tooltip?: string;
  component: ComponentType<any>;
  props: any;
  /** 预览标签（斜体）：下一个预览会替换它。 */
  preview?: boolean;
  /** 返回 false 阻止关闭（例如有未保存内容）。 */
  beforeClose?: () => boolean | Promise<boolean>;
  /** 一次关几个标签时先问这个：只处理未保存的内容，不释放资源。返回 false 表示要留下。 */
  mayClose?: () => boolean | Promise<boolean>;
  /** 问过之后又决定留下。 */
  onStay?: () => void;
}

/** Git 工具窗口中的标签：主日志固定存在，其余可关闭。 */
export interface GitTab {
  id: string;
  title: string;
  component: ComponentType<any>;
  props: any;
  closable: boolean;
}

interface State {
  visible: Record<ToolWindowId, boolean>;
  /** 放大的工具窗口。底部的只挤掉编辑区，左右两侧的挤掉中间整列；其余各侧照常。 */
  maximized: ToolWindowId | null;
  /** 放大时打开了文件，先让出编辑区。before 是那时已经开着的标签：后来打开的都关掉以后，再放大回去。 */
  yielded: { id: ToolWindowId; before: string[] } | null;
  editors: EditorTab[];
  activeEditor: string | null;
  gitTabs: GitTab[];
  activeGitTab: string | null;
  /** 提交工具窗口中的子标签。 */
  commitTab: 'changes' | 'shelf' | 'stash';
}

export const useLayout = create<State>(() => ({
  visible: {},
  maximized: null,
  yielded: null,
  editors: [],
  activeEditor: null,
  gitTabs: [],
  activeGitTab: null,
  commitTab: 'changes',
}));

const VISIBLE = 'layout.visible';
type Shown = Record<ToolWindowId, boolean>;

/** 工具窗口的开合每个项目各记各的。没有记录的项目：默认就开着的窗口照用户平时的习惯，临时打开的（终端、运行、查找）不跟过来。 */
function visibleFor(path: string | null): Shown {
  const usual: Shown = getSettings().ui[VISIBLE] ?? {};
  const own: Shown | undefined = path === null ? undefined : getSettings().ui[`${VISIBLE}:${path}`];
  const visible: Shown = {};
  eachToolWindow((d) => {
    const show = own?.[d.id] ?? (!!d.visible && (usual[d.id] ?? true));
    // 同一侧只能有一个；没有记录过的窗口不能挤掉用户上次留下的。
    const taken = show && Object.keys(visible).some((id) => visible[id] && getToolWindow(id)?.edge === d.edge && sameSlot(viewModeOf(id), viewModeOf(d.id)));
    visible[d.id] = show && !taken;
  });
  return visible;
}
export const hasOwnLayout = (path: string) => !!getSettings().ui[`${VISIBLE}:${path}`];

function saveVisible() {
  const { visible } = useLayout.getState();
  const path = useProject.getState().project?.path;
  if (path !== undefined) setUiState(`${VISIBLE}:${path}`, visible);
  setUiState(VISIBLE, visible);
}

export function initLayout() {
  if (panelId) return useLayout.setState({ visible: { [panelId]: true } });
  useLayout.setState({ visible: visibleFor(null) });
  useProject.subscribe((s, prev) => {
    if (s.project?.id === prev.project?.id) return;
    if (s.project) return useLayout.setState({ visible: visibleFor(s.project.path) });
    // 离开项目时就清空：等到下一个项目来了再清，会把它刚恢复的日志标签一起收掉。
    const gitTabs = useLayout.getState().gitTabs.filter((t) => !t.closable);
    useLayout.setState({ gitTabs, activeGitTab: gitTabs[0]?.id ?? null, editors: [], activeEditor: null, maximized: null, yielded: null, commitTab: 'changes' });
  });
}

const edge = (id: ToolWindowId) => getToolWindow(id)?.edge ?? 'left';

/** 要看的窗口正被放大的那个挡着：底部的几个轮流占着放大的位置，其余的让放大的先还原。 */
function uncover(id: ToolWindowId) {
  const { maximized: big } = useLayout.getState();
  if (!big || big === id || !isDocked(viewModeOf(id))) return;
  if (edge(big) === 'bottom' && edge(id) === 'bottom') useLayout.setState({ maximized: id });
  else if (edge(id) === edge(big) || (edge(id) === 'bottom' && edge(big) !== 'bottom')) useLayout.setState({ maximized: null });
}

export function setToolWindowVisible(id: ToolWindowId, visible: boolean) {
  // 独立窗口里只有它自己；其余的在主窗口里显示。
  if (panelId) return id === panelId ? void (visible || windowHost.close(id)) : visible ? windowHost.activate(id) : undefined;
  const before = !!useLayout.getState().visible[id];
  if (visible) uncover(id);
  useLayout.setState((s) => ({
    visible: { ...s.visible, [id]: visible },
    maximized: !visible && s.maximized === id ? null : s.maximized,
    yielded: !visible && s.yielded?.id === id ? null : s.yielded,
  }));
  saveVisible();
  if (before !== visible && viewModeOf(id) === 'window') windowHost[visible ? 'open' : 'close'](id);
}

/** 显示工具窗口并聚焦其中带 data-tool-window-focus 的元素。 */
export function activateToolWindow(id: ToolWindowId) {
  const shown = useLayout.getState().visible[id];
  if (!shown) setToolWindowVisible(id, true);
  else uncover(id);
  if (panelId ? id !== panelId : viewModeOf(id) === 'window') return void (shown && windowHost.focus(id));
  requestAnimationFrame(() => {
    const w = document.querySelector<HTMLElement>(`[data-tool-window="${id}"]`);
    (w?.querySelector<HTMLElement>('[data-tool-window-focus]') ?? w)?.focus();
  });
}

/** 与 IDEA 的 Alt+N 一致：未显示则显示并聚焦；已聚焦则隐藏；仅可见则聚焦。 */
export function toggleToolWindow(id: ToolWindowId) {
  if (viewModeOf(id) === 'window') return activateToolWindow(id);
  const visible = useLayout.getState().visible[id];
  const el = document.querySelector(`[data-tool-window="${id}"]`);
  if (visible && el?.contains(document.activeElement)) setToolWindowVisible(id, false);
  else activateToolWindow(id);
}

/** 放大有没有用：底部的窗口在没有打开文件时本来就占满了中间。 */
export const canMaximize = (s: Pick<State, 'maximized' | 'editors'>, id: ToolWindowId) => s.maximized === id || s.editors.length > 0 || edge(id) !== 'bottom' || !isDocked(viewModeOf(id));

export function toggleMaximized(id: ToolWindowId) {
  if (canMaximize(useLayout.getState(), id)) useLayout.setState((s) => ({ maximized: s.maximized === id ? null : id, yielded: null }));
}

/** 编辑区被放大的窗口挤掉了：让出来。 */
export function showEditors() {
  const { maximized, editors } = useLayout.getState();
  if (maximized) useLayout.setState({ maximized: null, yielded: { id: maximized, before: editors.map((e) => e.id) } });
}

export function openEditor(tab: EditorTab, quiet = false) {
  if (!quiet) showEditors();
  useLayout.setState((s) => {
    const same = s.editors.findIndex((e) => e.id === tab.id);
    let editors: EditorTab[];
    if (same >= 0) editors = s.editors.map((e, i) => (i === same ? { ...tab, preview: e.preview && tab.preview } : e));
    else {
      const old = tab.preview ? s.editors.findIndex((e) => e.preview) : -1;
      editors = old >= 0 ? s.editors.map((e, i) => (i === old ? tab : e)) : [...s.editors, tab];
    }
    return { editors, activeEditor: tab.id };
  });
}

export async function closeEditor(id: string): Promise<boolean> {
  const tab = useLayout.getState().editors.find((e) => e.id === id);
  if (!tab) return true;
  if (tab.beforeClose && !(await tab.beforeClose())) return false;
  useLayout.setState((s) => {
    const i = s.editors.findIndex((e) => e.id === id);
    const editors = s.editors.filter((e) => e.id !== id);
    const back = !!s.yielded && editors.length > 0 && editors.every((e) => s.yielded!.before.includes(e.id));
    return {
      editors,
      activeEditor: s.activeEditor === id ? (editors[Math.min(i, editors.length - 1)]?.id ?? null) : s.activeEditor,
      ...(back && { maximized: s.yielded!.id, yielded: null }),
    };
  });
  return true;
}

/** 一起关掉：先逐个问完，都同意了才关。途中有一个选择留下，就一个也不关。 */
export async function closeEditors(ids: readonly string[]): Promise<boolean> {
  for (const id of ids) {
    const tab = useLayout.getState().editors.find((e) => e.id === id);
    if (tab?.mayClose && !(await tab.mayClose())) {
      for (const e of useLayout.getState().editors) if (ids.includes(e.id)) e.onStay?.();
      return false;
    }
  }
  for (const id of ids) if (!(await closeEditor(id))) return false;
  return true;
}

/** 用户转去看编辑区的某个标签：不再放大回去。 */
export function activateEditor(id: string) {
  useLayout.setState({ activeEditor: id, maximized: null, yielded: null });
}

export function openGitTab(tab: GitTab) {
  useLayout.setState((s) => ({
    gitTabs: s.gitTabs.some((t) => t.id === tab.id) ? s.gitTabs.map((t) => (t.id === tab.id ? tab : t)) : [...s.gitTabs, tab],
    activeGitTab: tab.id,
  }));
  activateToolWindow('git');
}

export function closeGitTab(id: string) {
  useLayout.setState((s) => {
    const i = s.gitTabs.findIndex((t) => t.id === id);
    if (i < 0 || !s.gitTabs[i].closable) return s;
    const gitTabs = s.gitTabs.filter((t) => t.id !== id);
    return { gitTabs, activeGitTab: s.activeGitTab === id ? (gitTabs[Math.max(0, i - 1)]?.id ?? null) : s.activeGitTab };
  });
}

export function setCommitTab(tab: State['commitTab']) {
  useLayout.setState({ commitTab: tab });
  activateToolWindow('commit');
}
