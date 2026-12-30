/** 主菜单 Git 与主工具栏用到的动作里不归某个功能管的那些；推送、合并、分支等由各功能自己登记。 */
import { registerActions } from '@/actions/registry';
import type { Action, Shortcut } from '@/actions/registry';
import type { CommitItem, FileId } from '@/api/contract';
import { tr } from '@/i18n';
import { services } from '@/services';
import type { Services } from '@/services';
import { useChanges } from '@/state/changes';
import { activateToolWindow, setCommitTab, useLayout } from '@/state/layout';
import { useProject } from '@/state/project';
import { choose, runActionLater } from './util';
import { hasConflicts, pickRepo, reposIn } from '../repoOps';
import { guardAction, hasService } from '../serviceUtil';
import { hasSlot } from '../slots';

const hasRepos = () => useProject.getState().repos.length > 0;

interface Def {
  id: string;
  en: string;
  zh: string;
  icon?: string;
  shortcut?: Shortcut;
  needs?: keyof Services;
  enabled?: () => boolean;
  visible?: () => boolean;
  run: () => unknown;
}

const make = (d: Def): Action => ({
  id: d.id,
  text: () => tr(d.en, d.zh),
  icon: d.icon,
  shortcut: d.shortcut,
  isVisible: d.visible,
  isEnabled: () => hasRepos() && (!d.needs || hasService(d.needs)) && (d.enabled?.() ?? true),
  run: guardAction(d.run),
});

const inState = (state: 'merging' | 'rebasing' | 'cherryPicking' | 'reverting') => () => reposIn(state).length > 0;
const withRepo = (state: 'merging' | 'rebasing' | 'cherryPicking' | 'reverting', fn: (root: string) => unknown) => async () => {
  const root = await pickRepo(reposIn(state));
  if (root) await fn(root);
};

function allChanges(): CommitItem[] {
  return (useChanges.getState().snapshot?.changelists ?? []).flatMap((l) => l.changes.map((c) => ({ root: c.root, path: c.path, ...(c.oldPath ? { oldPath: c.oldPath } : null) })));
}

/** 提交窗口中勾选的改动；没有勾选时取全部本地改动。 */
function targetItems(): CommitItem[] {
  const included = hasService('includedItems') ? services.includedItems() : [];
  return included.length ? included : allChanges();
}
const hasChanges = () => (useChanges.getState().snapshot?.changelists ?? []).some((l) => l.changes.length > 0);

/** 居中的快速列表；前九项可用数字键直接执行。 */
async function operationsPopup() {
  const ids = ['git.commit', 'git.rollback', '-', 'git.update', 'git.push', 'git.fetch', '-', 'git.branches', 'git.newBranch', 'git.stash', 'git.unstash', 'git.showLog', '-', 'git.createPatch', 'git.applyPatch', 'git.manageRemotes'];
  const id = await choose(tr('VCS Operations', 'VCS 操作'), ids);
  if (id) runActionLater(id);
}

export function showLog() {
  useLayout.setState({ activeGitTab: 'log' });
  activateToolWindow('git');
}

const defs: Def[] = [
  { id: 'git.commit', en: 'Commit…', zh: '提交…', icon: 'commit', shortcut: { mac: 'Mod+K', win: 'Ctrl+K' }, needs: 'openCommit', run: () => services.openCommit() },
  { id: 'git.abortMerge', en: 'Abort Merge', zh: '中止合并', icon: 'abort', needs: 'abortOperation', visible: inState('merging'), run: withRepo('merging', (r) => services.abortOperation(r)) },
  { id: 'git.continueRebase', en: 'Continue Rebase', zh: '继续变基', icon: 'resolveContinue', needs: 'continueRebase', visible: inState('rebasing'), run: withRepo('rebasing', (r) => services.continueRebase(r)) },
  { id: 'git.skipRebase', en: 'Skip Commit', zh: '跳过提交', icon: 'skipCommit', needs: 'skipOperation', visible: inState('rebasing'), run: withRepo('rebasing', (r) => services.skipOperation(r)) },
  { id: 'git.abortRebase', en: 'Abort Rebase', zh: '中止变基', icon: 'abort', needs: 'abortOperation', visible: inState('rebasing'), run: withRepo('rebasing', (r) => services.abortOperation(r)) },
  { id: 'git.resolveConflicts', en: 'Resolve Conflicts…', zh: '解决冲突…', icon: 'resolveContinue', needs: 'resolveConflicts', enabled: hasConflicts, run: () => services.resolveConflicts() },
  { id: 'git.showLog', en: 'Show Git Log', zh: '显示 Git 日志', icon: 'twVcs', run: showLog },
  { id: 'git.createPatch', en: 'Create Patch from Local Changes…', zh: '从本地更改创建补丁…', icon: 'patch', needs: 'createPatch', enabled: hasChanges, run: () => services.createPatch({ kind: 'local', items: targetItems() }, 'changes.patch') },
  { id: 'git.applyPatch', en: 'Apply Patch…', zh: '应用补丁…', needs: 'applyPatch', run: () => services.applyPatch('file') },
  { id: 'git.applyPatchClipboard', en: 'Apply Patch from Clipboard…', zh: '应用剪贴板中的补丁…', needs: 'applyPatch', run: () => services.applyPatch('clipboard') },
  { id: 'git.shelve', en: 'Shelve Changes…', zh: '搁置更改…', icon: 'shelve', needs: 'shelve', enabled: hasChanges, run: () => services.shelve(targetItems()) },
  { id: 'git.showShelf', en: 'Show Shelf', zh: '显示搁置', enabled: () => hasSlot('shelfTab'), run: () => setCommitTab('shelf') },
  { id: 'git.stash', en: 'Stash Changes…', zh: '贮藏更改…', icon: 'stash', needs: 'openStashDialog', run: () => services.openStashDialog() },
  { id: 'git.unstash', en: 'Unstash Changes…', zh: '取消贮藏…', enabled: () => hasSlot('stashTab'), run: () => setCommitTab('stash') },
  { id: 'git.operations', en: 'VCS Operations Popup…', zh: 'VCS 操作弹窗…', shortcut: { mac: 'Ctrl+V', win: 'Alt+Backquote' }, run: operationsPopup },
  { id: 'git.abortRevert', en: 'Abort Revert', zh: '中止还原', icon: 'abort', needs: 'abortOperation', visible: inState('reverting'), run: withRepo('reverting', (r) => services.abortOperation(r)) },
  { id: 'git.abortCherryPick', en: 'Abort Cherry-Pick', zh: '中止拣选', icon: 'abort', needs: 'abortOperation', visible: inState('cherryPicking'), run: withRepo('cherryPicking', (r) => services.abortOperation(r)) },
];

/** 当前编辑器标签对应的文件；差异、文件标签的 props 里带有 file / ref。 */
export function currentFile(): FileId | null {
  const s = useLayout.getState();
  const p = s.editors.find((e) => e.id === s.activeEditor)?.props;
  const f = p?.ref ?? p?.file ?? p?.request?.files?.[p?.request?.index ?? 0] ?? p?.req?.ref;
  return f?.root && f?.path ? { root: f.root, path: f.path } : null;
}

export const registerGitActions = () => registerActions(...defs.map(make));
