/** 工具窗口的视图模式：停靠、浮在内容上、浮动、独立窗口。每个窗口各自记住。 */
import { getSettings, setUiState, useSettings } from './settings';
import { getToolWindow } from './toolWindows';

/**
 * pinned：停靠，占一块地方，一直在。
 * unpinned：停靠，焦点离开就收起。
 * undock：盖在内容上面，不挤占编辑区，焦点离开就收起。
 * float：在主窗口里自由移动和缩放，一直在。
 * window：独立的系统窗口，可以放到另一块屏幕上。
 */
export type ViewMode = 'pinned' | 'unpinned' | 'undock' | 'float' | 'window';
export const VIEW_MODES: ViewMode[] = ['pinned', 'unpinned', 'undock', 'float', 'window'];

export interface Bounds {
  x: number;
  y: number;
  w: number;
  h: number;
}

const MODES = 'layout.viewMode';
type Ui = Record<string, any>;

/** 这个页面只显示一个工具窗口（独立窗口模式）时，是哪一个。 */
export const panelId: string | null = typeof location === 'undefined' ? null : new URLSearchParams(location.search).get('panel');

const modeIn = (ui: Ui, id: string): ViewMode => {
  const m = ui[MODES]?.[id] as ViewMode | undefined;
  if (!m || !VIEW_MODES.includes(m)) return 'pinned';
  return m === 'window' && !getToolWindow(id)?.detachable ? 'float' : m;
};
export const viewModeOf = (id: string): ViewMode => (panelId ? 'pinned' : modeIn(getSettings().ui, id));
export function useViewMode(id: string): ViewMode {
  const m = useSettings((s) => modeIn(s.ui, id));
  return panelId ? 'pinned' : m;
}
/** 订阅全部模式；布局用。 */
export function useViewModes(): (id: string) => ViewMode {
  const ui = useSettings((s) => s.ui[MODES]);
  return (id) => (panelId ? 'pinned' : modeIn({ [MODES]: ui }, id));
}
export function saveViewMode(id: string, mode: ViewMode) {
  setUiState(MODES, { ...(getSettings().ui[MODES] as Record<string, ViewMode> | undefined), [id]: mode });
}

/** 占着一侧位置的；同一侧只能有一个。 */
export const isDocked = (m: ViewMode) => m === 'pinned' || m === 'unpinned';
/** 焦点离开就收起的。 */
export const autoHides = (m: ViewMode) => m === 'unpinned' || m === 'undock';
/** 同一侧、同一层的两个窗口不能同时显示；浮动与独立窗口各占各的地方。 */
export const sameSlot = (a: ViewMode, b: ViewMode) => (isDocked(a) && isDocked(b)) || (a === 'undock' && b === 'undock');

export const floatKey = (id: string) => `layout.float.${id}`;

/** 独立窗口由外壳实现；没有实现时什么都不做。 */
export const windowHost = {
  open: (_id: string) => {},
  focus: (_id: string) => {},
  close: (_id: string) => {},
  /** 本页面就是独立窗口时，要求主窗口显示另一个工具窗口。 */
  activate: (_id: string) => {},
};
