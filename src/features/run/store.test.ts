import { beforeEach, expect, it, vi } from 'vitest';

const io = vi.hoisted(() => ({ rpc: vi.fn(), on: new Map<string, (e: any) => void>() }));
vi.mock('@/api/client', async (real) => ({ ...(await real<object>()), rpc: io.rpc, on: (name: string, f: (e: any) => void) => (io.on.set(name, f), () => {}) }));
const { initRuns, reloadRuns, useRuns } = await import('./store');
const { useProject } = await import('@/state/project');

const list = (phase: string, configs: unknown[] = []) => ({ configs, problems: [], sessions: [{ id: 's', name: 'x', phase }] });
beforeEach(() => io.rpc.mockReset());

it('等列表的时候程序已经退出：列表里的旧状态不盖掉它', async () => {
  let answer!: (r: unknown) => void;
  io.rpc.mockImplementation(async (cmd: string) => (cmd === 'run.list' ? new Promise((r) => (answer = r)) : []));
  useProject.setState({ project: { id: 'p', path: '/p', name: 'p', roots: [] } as any });
  initRuns();
  await vi.waitFor(() => expect(answer).toBeTruthy());
  answer(list('starting'));
  await vi.waitFor(() => expect(useRuns.getState().sessions[0]?.phase).toBe('starting'));

  const reading = reloadRuns();
  await Promise.resolve();
  const old = answer;
  io.on.get('run.sessions')!({ project: 'p', sessions: [{ id: 's', name: 'x', phase: 'exited' }] });
  old(list('running', [{ id: 'c' }]));
  await reading;
  expect(useRuns.getState().sessions[0].phase).toBe('exited');
  expect(useRuns.getState().configs).toEqual([{ id: 'c' }]);

  // 先发的后到，也不用它。
  const first = reloadRuns();
  await Promise.resolve();
  const early = answer;
  const second = reloadRuns();
  await Promise.resolve();
  answer(list('running'));
  await second;
  early(list('starting'));
  await first;
  expect(useRuns.getState().sessions[0].phase).toBe('running');
});
