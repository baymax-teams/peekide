/** 提交进行到哪一步。每个项目一份：一个项目还在提交，不影响另一个。 */
import { create } from 'zustand';
import { isParked, onProjectClosed, useProject } from '@/state/project';
import { setAmendBusy } from './amend';
import type { CheckFailure } from './checks';
import { isCurrentProject } from './common';

export interface Flow {
  phase: 'idle' | 'adding' | 'checks' | 'committing';
  taskId: string | null;
  /** 消息框下方的红字。 */
  error: string | null;
  failures: CheckFailure[];
  /** 上次检查失败，再点一次跳过它们。 */
  skipEarly: boolean;
}
const IDLE: Flow = { phase: 'idle', taskId: null, error: null, failures: [], skipEarly: false };
const useFlows = create<Record<string, Flow>>(() => ({}));

export const flowOf = (project: string): Flow => useFlows.getState()[project] ?? IDLE;
export const flowNow = () => flowOf(useProject.getState().project?.id ?? '');
export const isBusy = () => flowNow().phase !== 'idle';
/** 当前项目的。 */
export function useFlow<T>(pick: (f: Flow) => T): T {
  const project = useProject((s) => s.project?.id ?? '');
  return useFlows((s) => pick(s[project] ?? IDLE));
}
/** 没写的几项都回到初始值。 */
export const setFlow = (project: string, f: Partial<Flow> = {}) => useFlows.setState({ [project]: { ...IDLE, ...f } });

/** 一次提交。还在准备时换走项目就作废，换回来也不再继续；交给 Git 之后换走不受影响。 */
export interface Run {
  readonly project: string;
  /** 已经交给 Git。 */
  started: boolean;
  dropped: boolean;
}
let latest: Run | null = null;
export function prepare(project: string): Run {
  setFlow(project, { phase: 'checks' });
  return (latest = { project, started: false, dropped: false });
}
/** 从这个项目换走。 */
export function leaveFlow(project: string) {
  if (flowOf(project).phase === 'committing') return;
  if (latest?.project === project && !latest.started) latest.dropped = true;
  setAmendBusy(project, false);
  setFlow(project);
}

const waiting = new Map<string, (shown: boolean) => void>();
/** 等项目回到界面上。没有留在后台的、等的时候被关掉的，返回 false。 */
export function whenShown(project: string): Promise<boolean> {
  if (isCurrentProject(project)) return Promise.resolve(true);
  return isParked(project) ? new Promise((done) => waiting.set(project, done)) : Promise.resolve(false);
}
const arrived = (project: string, shown: boolean) => {
  waiting.get(project)?.(shown);
  waiting.delete(project);
};
useProject.subscribe((s, prev) => s.project && s.project.id !== prev.project?.id && arrived(s.project.id, true));
onProjectClosed((id) => arrived(id, false));
