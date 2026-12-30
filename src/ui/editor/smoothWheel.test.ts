import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useSettingsStore } from '@/state/settings';
import { Glide, wheelStep } from './smoothWheel';

const wheel = (deltaY: number, o: Partial<WheelEvent> = {}) => ({ deltaX: 0, deltaY, deltaMode: 0, shiftKey: false, ...o });

it('一格走三行；触控板、macOS、按行按页的增量照原样', () => {
  expect(wheelStep(wheel(100), 20, 600, false)).toEqual({ dx: 0, dy: expect.closeTo(60), notched: true });
  // 系统里改成一格六行，或一下滚了两格。
  expect(wheelStep(wheel(-200), 20, 600, false).dy).toBeCloseTo(-120);
  expect(wheelStep(wheel(12), 20, 600, false)).toEqual({ dx: 0, dy: 12, notched: false });
  expect(wheelStep(wheel(100), 20, 600, true)).toEqual({ dx: 0, dy: 100, notched: false });
  expect(wheelStep(wheel(3, { deltaMode: 1 }), 20, 600, false).dy).toBe(60);
  expect(wheelStep(wheel(1, { deltaMode: 2 }), 20, 600, false).dy).toBe(600);
  expect(wheelStep(wheel(100, { shiftKey: true }), 20, 600, false)).toEqual({ dx: 100, dy: 0, notched: false });
  expect(wheelStep(wheel(30, { deltaX: 8 }), 20, 600, false)).toEqual({ dx: 0, dy: 30, notched: false });
});

let frames: FrameRequestCallback[] = [];
let now = 0;
beforeEach(() => {
  [frames, now] = [[], 0];
  vi.stubGlobal('requestAnimationFrame', (f: FrameRequestCallback) => frames.push(f));
  vi.stubGlobal('cancelAnimationFrame', (id: number) => void (frames[id - 1] = () => {}));
  vi.spyOn(performance, 'now').mockImplementation(() => now);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useSettingsStore.setState({ settings: null });
});

/** 能滚 0..max、像浏览器一样取整的元素。 */
const box = (max = 1000) => {
  let top = 0;
  return { clientHeight: 300, get scrollTop() { return top; }, set scrollTop(v: number) { top = Math.max(0, Math.min(max, Math.round(v))); } } as unknown as HTMLElement;
};
const frame = () => {
  now += 16;
  const f = frames[frames.length - 1];
  const before = frames.length;
  f(now);
  return frames.length > before;
};
const run = (max = 200) => {
  let n = 1;
  while (frame() && n < max) n++;
  return n;
};

it('先快后慢地到位，途中改目标接着滑', () => {
  const el = box();
  const moved = vi.fn();
  const g = new Glide(el, moved);
  g.to(60);
  const steps: number[] = [];
  let last = 0;
  while (frame()) (steps.push(el.scrollTop - last), (last = el.scrollTop));
  expect(el.scrollTop).toBe(60);
  expect(g.goal).toBeNull();
  expect(steps[0]).toBeGreaterThan(steps[3]);
  expect(steps.every((s) => s > 0)).toBe(true);
  // 一格的过渡在 0.3 秒之内。
  expect(steps.length).toBeLessThan(19);
  expect(moved.mock.calls.length).toBeGreaterThan(steps.length);

  g.to(120);
  frame();
  frame();
  const mid = el.scrollTop;
  expect(mid).toBeGreaterThan(60);
  g.to(180);
  run();
  expect(el.scrollTop).toBe(180);
});

it('位置被别的事改了：小的平移跟着走，跳到别处就停；到头也停', () => {
  const el = box();
  const g = new Glide(el);
  g.to(100);
  frame();
  el.scrollTop += 30;
  run();
  expect(el.scrollTop).toBe(130);

  g.to(200);
  frame();
  el.scrollTop = 800;
  run();
  expect(el.scrollTop).toBe(800);
  expect(g.goal).toBeNull();

  g.to(5000);
  expect(run()).toBeLessThan(200);
  expect(el.scrollTop).toBe(1000);
  expect(g.goal).toBeNull();
});

it('设置里关掉后一步到位', () => {
  useSettingsStore.setState({ settings: { ui: { 'editor.smoothScrolling': false } } as any });
  const el = box();
  new Glide(el).to(60);
  expect(el.scrollTop).toBe(60);
  expect(frames).toHaveLength(0);
});
