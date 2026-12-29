import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { settled } from './settled';

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

it('安静下来做一次', () => {
  const run = vi.fn();
  const later = settled(run, 700);
  later();
  vi.advanceTimersByTime(600);
  later();
  vi.advanceTimersByTime(699);
  expect(run).toHaveBeenCalledTimes(0);
  vi.advanceTimersByTime(1);
  expect(run).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(5000);
  expect(run).toHaveBeenCalledTimes(1);
});

it('一直不停时也隔一阵做一次', () => {
  const run = vi.fn();
  const later = settled(run, 700, 2000);
  for (let t = 0; t < 9000; t += 250) {
    later();
    vi.advanceTimersByTime(250);
  }
  expect(run.mock.calls.length).toBeGreaterThanOrEqual(4);
});

it('取消之后不再做，再来事件重新计时', () => {
  const run = vi.fn();
  const later = settled(run, 700, 2000);
  later();
  later.cancel();
  vi.advanceTimersByTime(3000);
  expect(run).toHaveBeenCalledTimes(0);
  later();
  vi.advanceTimersByTime(700);
  expect(run).toHaveBeenCalledTimes(1);
});

it('上一次没做完就等它做完，期间来过事件再补一次', async () => {
  let done = () => {};
  const run = vi.fn(() => new Promise<void>((ok) => (done = ok)));
  const later = settled(run, 100, 300);
  later();
  await vi.advanceTimersByTimeAsync(100);
  for (let i = 0; i < 10; i++) {
    later();
    await vi.advanceTimersByTimeAsync(100);
  }
  expect(run).toHaveBeenCalledTimes(1);
  done();
  await vi.advanceTimersByTimeAsync(100);
  expect(run).toHaveBeenCalledTimes(2);
  done();
  await vi.advanceTimersByTimeAsync(1000);
  expect(run).toHaveBeenCalledTimes(2);
});
