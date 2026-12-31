import { beforeEach, expect, it, vi } from 'vitest';

const rpc = vi.fn();
const events = new Map<string, (e: { project: string }) => void>();
vi.mock('@/api/client', () => ({ rpc: (cmd: string, args: unknown) => rpc(cmd, args), on: (name: string, f: never) => events.set(name, f), toRpcError: (e: unknown) => e }));

const { initDebug, setWatches, useDebug } = await import('./store');
const { useProject } = await import('@/state/project');

/** 每次调用都先挂着，由测试决定谁先回答。 */
let calls: { cmd: string; answer: (v: unknown) => void }[] = [];
const points = (watches: string[]) => ({ breakpoints: [], exceptions: [], muted: false, watches });
const next = async (cmd: string, v: unknown) => {
  const i = calls.findIndex((c) => c.cmd === cmd);
  calls.splice(i, 1)[0].answer(v);
  await new Promise((r) => setTimeout(r, 0));
};
beforeEach(() => {
  calls = [];
  rpc.mockImplementation((cmd: string) => new Promise((answer) => calls.push({ cmd, answer })));
});

it('刚加的监视不会被来晚的旧回答盖掉', async () => {
  useProject.setState({ project: { id: 'p', path: '/p', roots: [] } } as never);
  initDebug();
  calls = [];
  const changed = () => events.get('debug.breakpoints')!({ project: 'p' });
  const watches = () => useDebug.getState().watches;

  // 读取发出去之后才加的。
  changed();
  setWatches(['a']);
  await next('debug.points', points([]));
  expect(watches()).toEqual(['a']);
  await next('debug.setWatches', null);

  // 加了还没存下时发出的读取，后端给的也是旧的；不管哪个先回答。
  setWatches(['a', 'b']);
  changed();
  await next('debug.points', points(['a']));
  expect(watches()).toEqual(['a', 'b']);
  changed();
  await next('debug.setWatches', null);
  await next('debug.points', points(['a']));
  expect(watches()).toEqual(['a', 'b']);

  // 都存好之后照常以后端为准。两次读取回答的次序反了，后发的算数。
  changed();
  changed();
  calls.reverse();
  await next('debug.points', points(['c']));
  await next('debug.points', points(['old']));
  expect(watches()).toEqual(['c']);
});
