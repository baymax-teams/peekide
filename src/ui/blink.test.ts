import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { blinker } from './blink';

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

it('输入时先亮着，停下来才闪；停止后保持可见', () => {
  let on = true;
  const b = blinker((v) => (on = v));
  b.restart();
  vi.advanceTimersByTime(600);
  expect(on).toBe(false);
  b.restart();
  expect(on).toBe(true);
  vi.advanceTimersByTime(400);
  expect(on).toBe(true);
  vi.advanceTimersByTime(200);
  expect(on).toBe(false);
  b.stop();
  vi.advanceTimersByTime(5000);
  expect(on).toBe(true);
});
