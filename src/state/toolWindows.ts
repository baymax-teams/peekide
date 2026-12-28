/**
 * 工具窗口登记表。功能在自己的 `register.ts` 里登记即可出现在条带、菜单与快捷键中：
 * `registerToolWindow({ id: 'run', title: () => tr('Run', '运行'), icon: 'twRun_20', edge: 'bottom', order: 20, component: RunView })`。
 */
import type { ComponentType, CSSProperties } from 'react';
import { create } from 'zustand';
import type { Shortcut } from '@/actions/registry';
import type { ProjectInfo } from '@/api/contract';
import { useProject } from './project';

export type Edge = 'left' | 'right' | 'bottom';

export interface ToolWindowFrameProps {
  shown: boolean;
  style: CSSProperties;
}

export interface ToolWindowDef {
  id: string;
  title: () => string;
  /** 条带图标，20 像素。 */
  icon: string;
  /** 菜单图标，16 像素。 */
  menuIcon?: string;
  /** 同一侧同一时刻只显示一个。 */
  edge: Edge;
  /** 条带上的次序，小的在前。 */
  order: number;
  shortcut?: Shortcut;
  /** 从未调整过布局时是否显示。 */
  visible?: boolean;
  /** 没有打开的编辑器标签时占满中央。 */
  fill?: boolean;
  /** 在当前项目里是否有意义；返回 false 时条带、菜单里都不出现。 */
  available?: (p: ProjectInfo) => boolean;
  /** 条带图标上的圆点，作为 hook 调用。 */
  useDot?: () => boolean;
  /** 窗口内容；需要页签等定制外框时改用 frame。 */
  component?: ComponentType;
  frame?: ComponentType<ToolWindowFrameProps>;
  /** 能放进独立的系统窗口。那是另一个页面，状态要交接过去；都在后端的写 `{}` 即可。 */
  detachable?: Handoff;
}

export interface Handoff {
  /** 交出状态：只能是可以转成 JSON 的内容。 */
  give?: () => unknown;
  take?: (state: any) => void | Promise<void>;
}

const useRegistry = create<{ defs: readonly ToolWindowDef[] }>(() => ({ defs: [] }));
const listeners = new Set<(d: ToolWindowDef) => void>();

export function registerToolWindow(d: ToolWindowDef) {
  useRegistry.setState((s) => ({ defs: [...s.defs.filter((x) => x.id !== d.id), d].sort((a, b) => a.order - b.order) }));
  listeners.forEach((l) => l(d));
}

/** 依次处理已登记与之后登记的窗口。 */
export function eachToolWindow(f: (d: ToolWindowDef) => void) {
  listeners.add(f);
  useRegistry.getState().defs.forEach(f);
}

export const getToolWindow = (id: string) => useRegistry.getState().defs.find((d) => d.id === id);

const usable = (d: ToolWindowDef, p: ProjectInfo | null) => !!p && (d.available?.(p) ?? true);
export const isToolWindowAvailable = (id: string) => {
  const d = getToolWindow(id);
  return !!d && usable(d, useProject.getState().project);
};
/** 当前项目可用的窗口，按次序排列。 */
export const availableToolWindows = () => useRegistry.getState().defs.filter((d) => usable(d, useProject.getState().project));
export function useToolWindows(): readonly ToolWindowDef[] {
  const defs = useRegistry((s) => s.defs);
  const project = useProject((s) => s.project);
  return defs.filter((d) => usable(d, project));
}
