/**
 * 滚轮的平滑滚动。浏览器内核在 Windows 上一格跳 100 像素（五行左右）；系统关了动画、或者在远程桌面里时，连自带的过渡也没有。
 * 这里自己来：一格走三行，先快后慢地到位。触控板和 macOS 的增量本来就是连续的，不动它。
 */
import { type EditorView, ViewPlugin } from '@codemirror/view';
import { isMac } from '@/platform';
import { useSettingsStore } from '@/state/settings';
import { lineHeightFacet } from './spacers';

/** 系统默认的“每格三行”在浏览器里是 100 像素；用户在系统里改过行数时，像素数跟着变。 */
const PX_PER_LINE = 100 / 3;
/** 走完剩余路程的 63% 所用的毫秒数。 */
const TAU = 45;

export interface WheelStep {
  dx: number;
  dy: number;
  /** 一格一格的传统滚轮，需要补间。 */
  notched: boolean;
}

export function wheelStep(e: Pick<WheelEvent, 'deltaX' | 'deltaY' | 'deltaMode' | 'shiftKey'>, lineHeight: number, pageHeight: number, mac = isMac): WheelStep {
  const unit = e.deltaMode === 1 ? lineHeight : e.deltaMode === 2 ? pageHeight : 1;
  let dx = e.deltaX * unit;
  let dy = e.deltaY * unit;
  if (e.shiftKey && !dx) [dx, dy] = [dy, 0];
  // 触控板斜向滑动时锁定主轴，与系统行为一致。
  if (Math.abs(dy) >= Math.abs(dx)) dx = 0;
  else dy = 0;
  const notched = !mac && Math.abs(dy) >= 50;
  if (notched && e.deltaMode === 0) dy = (dy / PX_PER_LINE) * lineHeight;
  return { dx, dy, notched };
}

const smooth = () => useSettingsStore.getState().settings?.ui['editor.smoothScrolling'] !== false;

/** 把滚动位置平滑地带到 `goal`；途中可以改目标，速度不会断。 */
export class Glide {
  goal: number | null = null;
  private frame = 0;
  private at = 0;
  private time = 0;

  constructor(
    readonly el: HTMLElement,
    /** 每写入一次位置后调用。 */
    readonly moved: () => void = () => {},
  ) {}

  to(goal: number) {
    this.goal = goal;
    if (!smooth()) return this.finish();
    if (this.frame) return;
    this.at = this.el.scrollTop;
    this.time = performance.now();
    this.frame = requestAnimationFrame(this.tick);
  }

  stop() {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    this.goal = null;
  }

  private finish() {
    const { goal } = this;
    this.stop();
    if (goal === null) return;
    this.el.scrollTop = goal;
    this.moved();
  }

  private tick = (now: number) => {
    const shift = this.el.scrollTop - this.at;
    // 途中位置被别的事改了：上方内容的高度重新算过，就跟着平移；跳到了别处，就到此为止。
    if (Math.abs(shift) > this.el.clientHeight / 2) return this.stop();
    if (Math.abs(shift) > 1) this.goal! += shift;
    const from = this.el.scrollTop;
    const left = this.goal! - from;
    // 后台标签页回来时间隔会很长，不能一步跨完。
    const dt = Math.min(50, Math.max(1, now - this.time));
    this.time = now;
    const step = left * (1 - Math.exp(-dt / TAU));
    if (Math.abs(left) < 1) return this.finish();
    // 至少走一个像素，否则取整后会停在半路。
    this.el.scrollTop = from + (Math.abs(step) < 1 ? Math.sign(left) : step);
    this.at = this.el.scrollTop;
    this.moved();
    // 到头了：内容变短，或目标在范围之外。
    if (this.at === from) return this.stop();
    this.frame = requestAnimationFrame(this.tick);
  };
}

/** 从事件目标到滚动容器之间，还有别的东西能往这个方向滚：例如行间弹出的卡片。 */
function innerScrolls(e: WheelEvent, outer: HTMLElement, dy: number): boolean {
  for (let n = e.target as HTMLElement | null; n && n !== outer; n = n.parentElement) {
    if (n.scrollHeight <= n.clientHeight + 1 || !/auto|scroll/.test(getComputedStyle(n).overflowY)) continue;
    if (dy < 0 ? n.scrollTop > 0 : n.scrollTop < n.scrollHeight - n.clientHeight - 1) return true;
  }
  return false;
}

export interface SmoothWheelOptions {
  /** 收事件的元素自己不滚，滚的是另一个；这时触控板的增量也要转过去。 */
  scroller?: HTMLElement;
  lineHeight: () => number;
}

export function attachSmoothWheel(el: HTMLElement, { scroller = el, lineHeight }: SmoothWheelOptions): () => void {
  const glide = new Glide(scroller);
  const onWheel = (e: WheelEvent) => {
    if (e.ctrlKey || e.defaultPrevented) return;
    const { dx, dy, notched } = wheelStep(e, lineHeight(), scroller.clientHeight);
    if (!notched || !dy) {
      if (!dx) glide.stop();
      if (el === scroller) return;
      e.preventDefault();
      scroller.scrollTop += dy;
      scroller.scrollLeft += dx;
      return;
    }
    const max = scroller.scrollHeight - scroller.clientHeight;
    const from = glide.goal ?? scroller.scrollTop;
    // 已经到头：交给外层去滚。还在滑行时不能交，否则浏览器会在半路上再推一把。
    if (glide.goal === null && (dy < 0 ? from <= 0 : from >= max - 0.5)) return;
    if (innerScrolls(e, scroller, dy)) return;
    e.preventDefault();
    glide.to(Math.max(0, Math.min(max, from + dy)));
  };
  const press = () => glide.stop();
  el.addEventListener('wheel', onWheel, { passive: false });
  el.addEventListener('mousedown', press, true);
  el.addEventListener('keydown', press, true);
  return () => {
    glide.stop();
    el.removeEventListener('wheel', onWheel);
    el.removeEventListener('mousedown', press, true);
    el.removeEventListener('keydown', press, true);
  };
}

export const smoothWheel = ViewPlugin.fromClass(
  class {
    destroy: () => void;
    constructor(view: EditorView) {
      this.destroy = attachSmoothWheel(view.scrollDOM, { lineHeight: () => view.state.facet(lineHeightFacet) });
    }
  },
);
