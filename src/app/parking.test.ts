/** 换走再换回来：换走那一刻正在忙的事，不能让换回来的界面一直停在那里。 */
import { beforeEach, expect, it, vi } from 'vitest';

const { rpc } = vi.hoisted(() => ({ rpc: vi.fn() }));
vi.mock('@/api/client', async (load) => ({ ...(await load<object>()), rpc, on: () => () => {} }));
vi.stubGlobal('window', Object.assign(globalThis.window ?? {}, { addEventListener: () => {} }));

import { flowOf, leaveFlow, prepare, setFlow, whenShown } from '@/features/commit/flow';
import { freezeMessage, initMessage, typeMessage, useMessage } from '@/features/commit/message';
import { startRound, useReview } from '@/features/review/store';
import { initSearch, runSearch, setQuery, useSearch } from '@/features/search/store';
import { startIncomingChecks, useIncoming } from '@/features/sync/incoming';
import { useLayout } from '@/state/layout';
import { closeParked, swapProject, useProject } from '@/state/project';
import { useSettingsStore } from '@/state/settings';
import { mayDropTabs } from './tabs';

const next = (id: string) => ({ project: { id, path: `/${id}`, name: id, roots: [`/${id}`], dubiousRoots: [] } as any, repos: [{ root: `/${id}`, remotes: ['origin'], localBranches: [], remoteBranches: [] }] as any });
const calls = (cmd: string) => rpc.mock.calls.filter(([c]) => c === cmd);
let answer: Record<string, unknown> = {};

useSettingsStore.setState({ settings: { git: { stagingAreaEnabled: false, autoFetch: false }, changes: { changelistsEnabled: true }, commit: {}, appearance: {}, ui: {} } as any });
initMessage();
initSearch();
startIncomingChecks();

let n = 0;
let [a, b] = ['', ''];
beforeEach(() => {
  answer = {};
  rpc.mockReset().mockImplementation(async (cmd: string) => answer[cmd] ?? (cmd === 'repo.list' ? next(useProject.getState().project!.id).repos : cmd === 'sync.checkIncoming' ? [] : cmd === 'commit.prepare' ? { roots: [] } : cmd === 'review.get' ? { rounds: [], comments: [] } : []));
  n++;
  [a, b] = [`a${n}`, `b${n}`];
  swapProject(next(a), false);
});

it('提交途中换走，换回来消息框照常存草稿', () => {
  typeMessage('第一次');
  freezeMessage(true);
  swapProject(next(b), true);
  expect(useMessage.getState()).toMatchObject({ frozen: false, text: '' });
  swapProject(next(a), true);
  expect(useMessage.getState()).toMatchObject({ frozen: false, text: '第一次' });
});

it('还在准备的提交，换走就作废，换回来也不接着做；已经交给 Git 的不受影响', async () => {
  const early = prepare(a);
  leaveFlow(a);
  expect(early.dropped).toBe(true);
  expect(flowOf(a).phase).toBe('idle');

  const run = prepare(a);
  expect(early.dropped).toBe(true);
  run.started = true;
  setFlow(a, { phase: 'committing' });
  swapProject(next(b), true);
  leaveFlow(a);
  prepare(b);
  expect(run.dropped).toBe(false);
  expect([flowOf(a).phase, flowOf(b).phase]).toEqual(['committing', 'checks']);

  const shown = vi.fn();
  void whenShown(a).then(shown);
  await Promise.resolve();
  expect(shown).not.toHaveBeenCalled();
  swapProject(next(a), true);
  await vi.waitFor(() => expect(shown).toHaveBeenCalledWith(true));

  // 等的时候被关掉：不再等。
  swapProject(next(b), true);
  const gone = whenShown(a);
  await closeParked(a);
  expect(await gone).toBe(false);
  expect(await whenShown(a)).toBe(false);
});

it('搜到一半换走：结果不会出现在另一个项目里，换回来不会一直转圈', async () => {
  let found!: (r: unknown) => void;
  answer['search.text'] = new Promise((r) => (found = r));
  setQuery({ text: 'x' });
  const search = runSearch();
  await vi.waitFor(() => expect(calls('search.text')).toHaveLength(1));
  swapProject(next(b), true);
  expect(calls('app.cancelTask')).toHaveLength(1);
  found({ files: [{ file: { root: `/${a}`, path: 'f' }, matches: [] }], total: 1, truncated: false });
  await search;
  expect(useSearch.getState()).toMatchObject({ result: null, busy: false });
  swapProject(next(a), true);
  expect(useSearch.getState()).toMatchObject({ result: null, busy: false, query: { text: 'x' } });
});

it('开始新一轮时换走：按钮不会一直是灰的，也不动另一个项目', async () => {
  let started!: (r: unknown) => void;
  answer['review.start'] = new Promise((r) => (started = r));
  const start = startRound();
  expect(useReview.getState().busy).toBe(true);
  swapProject(next(b), true);
  useReview.setState({ busy: true, picked: 'mine' });
  started({ id: 'new' });
  await start;
  expect(useReview.getState()).toMatchObject({ busy: true, picked: 'mine' });
  swapProject(next(a), true);
  expect(useReview.getState().busy).toBe(false);
});

it('来回换标签时，没到时间就不再去问远程', async () => {
  await vi.waitFor(() => expect(useIncoming.getState().lastCheck).not.toBeNull());
  expect(calls('sync.checkIncoming')).toHaveLength(1);
  swapProject(next(b), true);
  await vi.waitFor(() => expect(calls('sync.checkIncoming')).toHaveLength(2));
  await vi.waitFor(() => expect(useIncoming.getState().lastCheck).not.toBeNull());
  for (const id of [a, b, a]) {
    swapProject(next(id), true);
    await Promise.resolve();
    await Promise.resolve();
  }
  expect(calls('sync.checkIncoming')).toHaveLength(2);
  // 过了二十分钟才再查。
  useIncoming.setState({ lastCheck: Date.now() - 21 * 60_000 });
  swapProject(next(b), true);
  swapProject(next(a), true);
  await vi.waitFor(() => expect(calls('sync.checkIncoming')).toHaveLength(3));
});

it('关后台项目时先同意放弃一份、又决定留下：那一份恢复原状', async () => {
  const stay = vi.fn();
  const tab = (id: string, ok: boolean) => ({ id, title: id, component: () => null, props: {}, mayClose: () => ok, onStay: () => stay(id) });
  useLayout.setState({ editors: [tab('放弃', true), tab('留下', false)] });
  swapProject(next(b), true);
  expect(await mayDropTabs(a)).toBe(false);
  expect(stay.mock.calls.flat()).toContain('放弃');
});
