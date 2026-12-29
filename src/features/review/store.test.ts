import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const { rpc, handlers } = vi.hoisted(() => ({ rpc: vi.fn(), handlers: new Map<string, (e: any) => void>() }));
vi.mock('@/api/client', async (load) => ({
  ...(await load<object>()),
  rpc,
  on: (k: string, f: (e: any) => void) => (handlers.set(k, f), () => {}),
}));

import { useLayout } from '@/state/layout';
import { useProject } from '@/state/project';
import { initReview, useReview } from './store';

initReview();
const reads = () => rpc.mock.calls.filter(([c]) => c === 'review.changes').length;

beforeEach(() => {
  vi.useFakeTimers();
  rpc.mockReset().mockResolvedValue([]);
  useProject.setState({ project: { id: 'p', path: '/r', roots: [] } as any });
  useLayout.setState((s) => ({ visible: { ...s.visible, review: true } }));
  useReview.setState({ rounds: [{ id: 'one' }] as any, picked: 'one' });
  rpc.mockClear();
});
afterEach(() => void vi.useRealTimers());

it('项目里不停有文件在变时，文件列表也会更新', async () => {
  for (let i = 0; i < 24; i++) {
    handlers.get('repo.changed')!({ project: 'p', root: '/r', kinds: ['worktree'] });
    await vi.advanceTimersByTimeAsync(250);
  }
  expect(reads()).toBeGreaterThanOrEqual(2);
});

it('留在后台的项目有变化时不用重读', async () => {
  handlers.get('repo.changed')!({ project: 'other', root: '/o', kinds: ['worktree'] });
  handlers.get('files.changed')!({ project: 'other' });
  await vi.advanceTimersByTimeAsync(5000);
  expect(reads()).toBe(0);
});
