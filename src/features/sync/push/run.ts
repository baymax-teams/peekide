/** 执行推送并通知结果。对话框关闭后在后台进行。 */
import { createElement } from 'react';
import { create } from 'zustand';
import { rpc } from '@/api/client';
import type { PushResult, PushSpec, Root } from '@/api/contract';
import { plural, tr } from '@/i18n';
import { openDialog } from '@/state/dialogs';
import { notify, notifyError } from '@/state/notifications';
import type { NotificationAction } from '@/state/notifications';
import { currentProject, reloadRepos, useProject } from '@/state/project';
import { getSettings, patchSettings } from '@/state/settings';
import { runTask } from '@/state/tasks';
import { confirm, messageBox, openExternal, refreshActions } from '@/ui';
import { allRepos, compact, isMulti, openConsoleAction, repoName } from '../common';
import { runUpdate, viewCommitsAction } from '../update';
import { countMatching } from '../updatePaths';
import { ForceMessage } from './ForceMessage';
import type { ForceTarget } from './ForceMessage';
import { pushLoop } from './loop';
import { RejectedDialog } from './RejectedDialog';
import { remoteLinks, summarize, targetName } from './texts';
import type { PushOutcome } from './texts';
import { emptyResult } from '../updateTexts';

export interface PushRequest {
  specs: PushSpec[];
  force: boolean;
  tags: 'none' | 'all' | 'followTags';
  noVerify: boolean;
}

const usePushing = create<{ running: boolean }>(() => ({ running: false }));
export const isPushing = () => usePushing.getState().running;

export async function confirmForcePush(items: ForceTarget[]): Promise<boolean> {
  const targets = [...new Set(items.map((i) => targetName(i.spec.target)))];
  const only = targets.length === 1 ? targets[0] : null;
  // 会去掉别人的提交时每次都问，不管以前是否选过不再提醒。
  const quiet = only && !items.some((i) => i.preview.overwritesOthers);
  const r = await confirm({
    title: tr('Force Push', '强制推送'),
    message: createElement(ForceMessage, { items }),
    okText: tr('Force Push', '强制推送'),
    type: 'warning',
    doNotAsk: quiet ? { key: `forcePush.${items.map((i) => i.spec.root).join('|')}.${only}`, text: tr("Don't warn about this target", '不再对此目标发出警告'), onlyOk: true } : undefined,
  });
  return !!r;
}

/** 远程有本地没见过的提交而被拒之后：取回来给用户看过，再按这个位置覆盖。 */
async function forceAnyway(req: PushRequest, stale: PushSpec[]) {
  try {
    const items = await runTask(tr('Fetching…', '正在获取…'), (taskId) =>
      Promise.all(stale.map(async (spec): Promise<ForceTarget> => {
        const preview = await rpc('sync.pushPreview', { root: spec.root, source: spec.source, target: spec.target, fetch: true, taskId });
        return { spec: { ...spec, expected: preview.remoteHash ?? '' }, preview };
      })));
    if (await confirmForcePush(items)) await executePush({ ...req, specs: items.map((i) => i.spec), force: true });
  } catch (e) {
    notifyError(tr('Push failed', '推送失败'), e, compact([openConsoleAction()]));
  }
}

let last: Promise<void> = Promise.resolve();
/** 排着队还没开始的。 */
const waiting = new Map<string, Promise<void>>();

/**
 * 一次只推一个，前一次没完就排在后面：接连几次“提交并推送”，哪一次都不能丢。
 * 推的是分支，轮到时有多少提交就推多少，所以一样的只排一次。
 */
export function executePush(req: PushRequest): Promise<void> {
  // 等待与推送期间可能换了项目：更新只能针对发起推送的那些仓库，换走之后只报告被拒。
  const project = currentProject().id;
  const roots = allRepos().map((r) => r.root);
  const key = JSON.stringify({ ...req, specs: req.specs.map((s) => (req.force ? s : { ...s, expected: undefined })) });
  let turn = waiting.get(key);
  if (!turn) {
    turn = last.then(() => {
      waiting.delete(key);
      return pushNow(req, project, roots);
    });
    last = turn.catch(() => {});
    waiting.set(key, turn);
  }
  return turn;
}

async function pushNow(req: PushRequest, project: string, roots: Root[]): Promise<void> {
  usePushing.setState({ running: true });
  refreshActions();
  try {
    const here = () => useProject.getState().project?.id === project;
    const outcome = await pushLoop(req.specs, req.force, {
      push: (specs) =>
        runTask(tr('Pushing…', '正在推送…'), (taskId) => rpc('sync.push', { specs, force: req.force, tags: req.tags, noVerify: req.noVerify, taskId })),
      autoUpdate: () => here() && getSettings().git.autoUpdateIfPushRejected,
      ask: async (rejected) => (here() ? askRejected(rejected) : null),
      defaultMethod: () => getSettings().git.updateMethod,
      update: async (method, asked) => {
        if (!here()) return { status: 'canceled', result: emptyResult() };
        const u = await runUpdate({ roots, method, mergeCommitsChecked: asked, quiet: true });
        return here() ? u : { ...u, status: 'canceled' };
      },
    });
    await notifyOutcome(req, outcome);
  } catch (e) {
    notifyError(tr('Push failed', '推送失败'), e, compact([openConsoleAction()]));
  } finally {
    usePushing.setState({ running: false });
    refreshActions();
    void reloadRepos().catch(() => {});
  }
}

async function askRejected(rejected: PushResult[]): Promise<{ method: 'merge' | 'rebase' } | null> {
  // 检查失败不阻断流程，只是少了“强烈建议合并”的提示。
  const risky = await rpc('sync.rebaseCheck', { roots: allRepos().filter((r) => r.branch).map((r) => r.root) }).then((r) => r.mergeCommits.length > 0, () => false);
  const c = await openDialog(RejectedDialog, { rejected, risky });
  if (!c) return null;
  // 因合并提交而临时改选的方式不写回，以免覆盖用户的偏好。
  const updateMethod = risky ? undefined : c.method;
  if (updateMethod || c.remember)
    await patchSettings({ git: { ...(updateMethod && { updateMethod }), ...(c.remember && { autoUpdateIfPushRejected: true }) } }).catch((e) => notifyError(tr('Could not save settings', '无法保存设置'), e));
  return c;
}

async function notifyOutcome(req: PushRequest, o: PushOutcome) {
  const s = summarize(o, (root) => (isMulti() ? repoName(root) : null));
  if (!s) return;
  const stale = req.specs.filter((x) => o.results.some((r) => r.root === x.root && r.status === 'rejectedStale'));
  const received = o.received.reduce((n, u) => n + u.commits, 0);
  const view = received > 0 && viewCommitsAction(o.received);
  const matching = view ? await countMatching(o.received.filter((u) => u.commits > 0)) : null;
  const actions: (NotificationAction | false)[] = [
    stale.length > 0 && { text: tr('Force push anyway', '仍然强制推送'), run: () => void forceAnyway(req, stale) },
    stale.length > 0 && { text: tr('What Is Force-with-Lease?', '什么是 Force-with-Lease？'), run: explainLease, keepOpen: true },
    view && { ...view, text: matching === null ? tr(`View received ${plural(received, 'commit', 'commits')}`, '查看收到的提交') : tr(`View ${matching} ${plural(matching, 'commit', 'commits')} matching the filter`, `查看符合过滤条件的 ${matching} 个提交`) },
    ...remoteLinks(o.output).map((l) => ({ text: l.text, run: () => openExternal(l.url), keepOpen: true })),
    s.type === 'error' && openConsoleAction(),
  ];
  notify({ key: 'sync.push', ...s, actions: compact(actions), sticky: s.type !== 'info' });
}

const explainLease = async () =>
  void (await messageBox({
    title: tr('What Is Force-with-Lease?', '什么是 Force-with-Lease？'),
    message: tr(
      "Force-with-lease push prevents overriding remote changes that haven't been fetched to the local repository.\n\nFetch recent changes to verify that they can be discarded safely and repeat the push operation.",
      'Force-with-lease 推送可以避免覆盖尚未获取到本地仓库的远程更改。\n\n请先获取最近的更改，确认可以安全丢弃后，再次推送。',
    ),
    type: 'info',
  }));
