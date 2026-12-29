/** 当前窗口打开的项目与仓库信息。 */
import { create } from 'zustand';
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

let keeping = false;
/** 正在换去别的项目：终端等只收起界面，里面的程序接着跑。 */
export const isSwitching = () => keeping;

/** keep：在同一个窗口里换去别的项目，不结束它的终端。 */
export async function closeProject(keep = false) {
  const p = useProject.getState().project;
  keeping = keep;
  try {
    useProject.setState({ project: null, repos: [], activeRoot: null, ready: false });
  } finally {
    keeping = false;
  }
  if (p) await rpc('project.close', { project: p.id, keepTerminals: keep });
}

const REPO_KINDS: RepoChangeKind[] = ['head', 'refs', 'state', 'config', 'stash', 'index'];

export function initProject() {
  on('repo.changed', (e) => {
    if (e.project === useProject.getState().project?.id && e.kinds.some((k) => REPO_KINDS.includes(k))) void reloadRepos();
  });
  on('project.changed', (p) => {
    if (p.id === useProject.getState().project?.id) {
      useProject.setState({ project: p });
      void reloadRepos();
    }
  });
}
