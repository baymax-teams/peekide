/** 当前窗口打开的项目与仓库信息。 */
import { create } from 'zustand';
import type { StoreApi } from 'zustand';
import { on, rpc } from '@/api/client';
import type { ProjectInfo, RepoChangeKind, RepoInfo, Root } from '@/api/contract';

interface State {
  project: ProjectInfo | null;
  repos: RepoInfo[];
  /** 多仓库时工具栏分支控件等默认作用的仓库。 */
  activeRoot: Root | null;
  /** 首次载入仓库信息完成。 */
  ready: boolean;
}

export const useProject = create<State>(() => ({ project: null, repos: [], activeRoot: null, ready: false }));

export function currentProject(): ProjectInfo {
  const p = useProject.getState().project;
  if (!p) throw new Error('no project');
  return p;
}

export function getRepo(root: Root): RepoInfo | undefined {
  return useProject.getState().repos.find((r) => r.root === root);
}

export function useRepo(root: Root | null | undefined): RepoInfo | undefined {
  return useProject((s) => s.repos.find((r) => r.root === root));
}

export function activeRepo(): RepoInfo | undefined {
  const s = useProject.getState();
  return s.repos.find((r) => r.root === s.activeRoot) ?? s.repos[0];
}

const inside = (path: string, dir: string) => path === dir || path.startsWith(dir.endsWith('/') || dir.endsWith('\\') ? dir : `${dir}${dir.includes('\\') ? '\\' : '/'}`);
/** 项目目录自身不属于任何仓库时，它也是一个可以浏览文件的根；否则为 null。 */
export function plainRoot(p: ProjectInfo | null): Root | null {
  return p && !p.roots.some((r) => inside(p.path, r)) ? p.path : null;
}

export function useActiveRepo(): RepoInfo | undefined {
  return useProject((s) => s.repos.find((r) => r.root === s.activeRoot) ?? s.repos[0]);
}

export function setActiveRoot(root: Root) {
  useProject.setState({ activeRoot: root });
}

/**
 * 包装一次读取：并发调用会合并，都等到最新一次读完才返回，结果不早于调用时刻。
 * 期间切换了项目则为新项目重读；被取代的那次读取失败（例如旧项目已关闭）与等待者无关，不抛出。
 */
export function coalesced(read: (project: string) => Promise<void>): () => Promise<void> {
  let running: Promise<void> | null = null;
  let again = false;
  const run = async () => {
    try {
      while (again) {
        again = false;
        const id = useProject.getState().project?.id;
        if (!id) return;
        try {
          await read(id);
        } catch (e) {
          if (useProject.getState().project?.id !== id) again = true;
          else if (!again) throw e;
        }
      }
    } finally {
      running = null;
    }
  };
  return () => {
    again = true;
    // 推迟到微任务：run 同步结束时不会留下已完成的 running。
    return (running ??= Promise.resolve().then(run));
  };
}

/** 重新读取仓库信息。 */
export const reloadRepos = coalesced(async (project) => {
  const repos = await rpc('repo.list', { project });
  if (useProject.getState().project?.id === project)
    useProject.setState((s) => ({ repos, ready: true, activeRoot: repos.some((r) => r.root === s.activeRoot) ? s.activeRoot : (repos[0]?.root ?? null) }));
});

export async function openProject(path: string): Promise<ProjectInfo> {
  const project = await rpc('project.open', { path });
  useProject.setState({ project, repos: [], activeRoot: project.roots[0] ?? null, ready: false });
  await reloadRepos();
  return project;
}

// ── 在同一个窗口里换项目 ──

/**
 * 项目标签开着时，换走的项目留在后台：后端不关，各处的内容也留着，换回来直接显示。
 * 换的时候各功能照旧清空、重新读取，紧接着把上次的内容放回去，读到新的再覆盖，所以不会先空一下。
 */
interface Keeper<T = any> {
  /** 换走时交出内容，之后与它再无关系。 */
  take(project: string): T;
  /** 换回来时放回去；此时项目已经换好，各功能也都清空过了。 */
  put(kept: T): void;
  /** 标签关掉了，不会再回来。 */
  drop?(kept: T): void;
}
interface Parked extends Pick<State, 'repos' | 'activeRoot'> {
  project: ProjectInfo;
  kept: unknown[];
}
const keepers: Keeper[] = [];
const parked = new Map<string, Parked>();

/** 登记的先后就是放回去的先后：依赖别人的要排在后面。 */
export const keepPerProject = <T>(k: Keeper<T>) => void keepers.push(k);
/** 整个 store 或其中几项随项目走。 */
export function keepStore<S extends object>(store: StoreApi<S>, ...keys: (keyof S)[]) {
  const pick = (s: S) => Object.fromEntries((keys.length ? keys : (Object.keys(s) as (keyof S)[])).map((k) => [k, s[k]])) as Partial<S>;
  keepPerProject<Partial<S>>({ take: () => pick(store.getState()), put: (kept) => store.setState(kept) });
}

export const parkedProjects = (): ProjectInfo[] => [...parked.values()].map((p) => p.project);
export const isParked = (id: string) => parked.has(id);

export interface NextProject {
  project: ProjectInfo;
  repos: RepoInfo[];
}
/** 在后端打开并读好仓库；界面此时还停在原来的项目上。 */
export async function prepareProject(path: string): Promise<NextProject> {
  const project = await rpc('project.open', { path });
  const repos = await rpc('repo.list', { project: project.id }).catch(async (e) => {
    await rpc('project.close', { project: project.id, keepTerminals: true }).catch(() => {});
    throw e;
  });
  return { project, repos };
}

let switching = false;
/** 正在换去别的项目：终端里的程序接着跑。 */
export const isSwitching = () => switching;

/** 一口气换过去，中间不等待，界面上看不到空白。keep：原来的留在后台。返回是不是从后台换回来的。 */
export function swapProject(next: NextProject, keep: boolean): boolean {
  const { project, repos, activeRoot } = useProject.getState();
  if (project && keep) parked.set(project.id, { project, repos, activeRoot, kept: keepers.map((k) => k.take(project.id)) });
  switching = true;
  try {
    useProject.setState({ project: null, repos: [], activeRoot: null, ready: false });
  } finally {
    switching = false;
  }
  const back = parked.get(next.project.id);
  parked.delete(next.project.id);
  const now = back ?? { ...next, activeRoot: next.repos[0]?.root ?? next.project.roots[0] ?? null };
  useProject.setState({ project: now.project, repos: now.repos, activeRoot: now.activeRoot, ready: true });
  if (!back) return false;
  keepers.forEach((k, i) => k.put(back.kept[i]));
  // 在后台的这段时间里可能有变化。
  void reloadRepos();
  return true;
}
/** 留在后台的那个项目；没有就返回 null。 */
export const parkedProject = (id: string): NextProject | null => parked.get(id) ?? null;

const closed: ((project: string) => void)[] = [];
/** 项目真正关掉时（不是换走）。 */
export const onProjectClosed = (f: (project: string) => void) => void closed.push(f);

/** 关掉留在后台的项目。 */
export async function closeParked(id: string) {
  const p = parked.get(id);
  if (!p) return;
  parked.delete(id);
  keepers.forEach((k, i) => k.drop?.(p.kept[i]));
  await finishProject(id);
}
/** 已经不在界面上的项目：结束它的终端，在后端关掉。 */
export async function finishProject(id: string) {
  closed.forEach((f) => f(id));
  await rpc('project.close', { project: id });
}

/** 关掉当前项目，窗口里不再有项目。 */
export async function closeProject() {
  const { project } = useProject.getState();
  useProject.setState({ project: null, repos: [], activeRoot: null, ready: false });
  if (project) await finishProject(project.id);
}

const REPO_KINDS: RepoChangeKind[] = ['head', 'refs', 'state', 'config', 'stash', 'index'];

export function initProject() {
  on('repo.changed', (e) => {
    if (e.project === useProject.getState().project?.id && e.kinds.some((k) => REPO_KINDS.includes(k))) void reloadRepos();
  });
  on('project.changed', (p) => {
    const away = parked.get(p.id);
    if (away) away.project = p;
    if (p.id === useProject.getState().project?.id) {
      useProject.setState({ project: p });
      void reloadRepos();
    }
  });
}
