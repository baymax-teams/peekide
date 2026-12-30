/** 本地改动快照。 */
import { create } from 'zustand';
import { on, rpc, toRpcError } from '@/api/client';
import type { ChangesSnapshot, FileId } from '@/api/contract';
import { tr } from '@/i18n';
import { errorMessage } from '@/api/errorMessage';
import { notify, removeNotification } from './notifications';
import { keepStore, useProject } from './project';

interface State {
  snapshot: ChangesSnapshot | null;
  loading: boolean;
}

export const useChanges = create<State>(() => ({ snapshot: null, loading: false }));
keepStore(useChanges, ({ snapshot }) => ({ snapshot }));

/** 文件在各处（选择集、展开状态等）的稳定键。 */
export const fileKey = (f: FileId) => `${f.root}\u0000${f.path}`;

let current: Promise<void> | null = null;
let again: 'get' | 'refresh' | null = null;

/** force 时后端会重新执行 git status。并发调用会合并；返回时快照一定不早于调用时刻。 */
export function reloadChanges(force = false): Promise<void> {
  if (!useProject.getState().project) return Promise.resolve();
  if (current) {
    again = force || again === 'refresh' ? 'refresh' : 'get';
    return current;
  }
  again = force ? 'refresh' : 'get';
  current = run().finally(() => {
    current = null;
    useChanges.setState({ loading: false });
  });
  return current;
}

async function run(): Promise<void> {
  useChanges.setState({ loading: true });
  while (again) {
    const mode = again;
    again = null;
    // 期间可能切换了项目，每轮重新取。
    const project = useProject.getState().project;
    if (!project) return;
    try {
      const snapshot = await rpc(mode === 'refresh' ? 'changes.refresh' : 'changes.get', { project: project.id });
      const s = useChanges.getState().snapshot;
      if (useProject.getState().project?.id === project.id && (!s || snapshot.version >= s.version)) {
        useChanges.setState({ snapshot });
        reportFailed(snapshot);
      }
    } catch (e) {
      // 项目已关闭或换掉：这次读取的失败不再有意义。
      if (!again && useProject.getState().project?.id === project.id) throw e;
    }
  }
}

/** 多个仓库里个别读不出来：其余照常显示，这里说明是哪一个。恢复之后收起提示。 */
function reportFailed({ errors = [] }: ChangesSnapshot) {
  if (!errors.length) return removeNotification('changes.failed');
  notify({ type: 'warning', key: 'changes.failed', title: tr('Some repositories could not be read', '部分仓库的更改没有读出来'), content: errors.map((e) => `${e.root.split(/[\\/]/).pop()}：${e.message}`).join('\n'), actions: [{ text: tr('Retry', '重试'), run: () => autoReload(true) }] });
}

/** 自动刷新没有调用者处理错误；变更列表读不出来时界面会一直是空的，必须说明原因。 */
function autoReload(force = false) {
  reloadChanges(force).catch((e) => {
    const err = toRpcError(e);
    if (err.canceled) return;
    // 不说的话，提交窗口会一直停在“正在加载更改”。
    if (err.code !== 'changelistsUnreadable') return void notify({ type: 'error', key: 'changes.failed', title: tr('Cannot read the changes', '无法读取更改'), content: errorMessage(err), actions: [{ text: tr('Retry', '重试'), run: () => autoReload(true) }] });
    notify({ type: 'error', key: 'changes.unreadable', title: tr('Cannot load changelists', '无法读取变更列表'), content: tr(`The file cannot be read and has been left untouched:\n${err.details?.path}`, `以下文件无法读取，内容保持不变：\n${err.details?.path}`), actions: [{ text: tr('Retry', '重试'), run: () => autoReload() }] });
  });
}

export function initChanges() {
  useProject.subscribe((s, prev) => {
    if (s.project?.id !== prev.project?.id) {
      useChanges.setState({ snapshot: null });
      if (s.project) autoReload();
    }
  });
  on('changes.updated', (e) => {
    if (e.project === useProject.getState().project?.id) autoReload();
  });
  on('repo.changed', (e) => {
    if (e.project === useProject.getState().project?.id && e.kinds.some((k) => k !== 'refs' && k !== 'stash')) autoReload();
  });
  // 窗口重新获得焦点时整体刷新一次，弥补文件监听遗漏。
  window.addEventListener('focus', () => autoReload(true));
}
