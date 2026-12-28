/** 浮动与浮在内容上的工具窗口：位置、拖动标题移动、拖动边缘缩放。 */
import type { CSSProperties, PointerEvent as ReactPointerEvent } from 'react';
import { setUiState, useUiState } from '@/state/settings';
import type { Edge } from '@/state/toolWindows';
import { floatKey } from '@/state/viewMode';
import type { Bounds } from '@/state/viewMode';
import { DEFAULT_WEIGHT, SIZE_KEY, clampWeight } from '../toolWindows';
import { INTERACTIVE } from './titlebar';

const MIN = { w: 260, h: 150 };
const initial = (edge: Edge): Bounds => (edge === 'bottom' ? { x: 120, y: 90, w: 820, h: 460 } : { x: edge === 'left' ? 60 : 420, y: 60, w: 420, h: 560 });

/** 主窗口变小后仍抓得到标题。 */
const placed = (b: Bounds): CSSProperties => ({
  position: 'absolute',
  left: `clamp(0px, ${b.x}px, calc(100% - 180px))`,
  top: `clamp(0px, ${b.y}px, calc(100% - 60px))`,
  width: `min(${b.w}px, 100%)`,
  height: `min(${b.h}px, 100%)`,
});

export function useFloatStyle(id: string, edge: Edge): CSSProperties {
  const [b] = useUiState<Bounds | undefined>(floatKey(id), undefined);
  return placed(b ?? initial(edge));
}
export function useOverlayStyle(edge: Edge): CSSProperties {
  const [weight] = useUiState(SIZE_KEY[edge], DEFAULT_WEIGHT[edge]);
  const size = `${(weight * 100).toFixed(3)}%`;
  if (edge === 'bottom') return { position: 'absolute', inset: 'auto 0 0 0', height: `max(120px, ${size})` };
  return { position: 'absolute', inset: edge === 'left' ? '0 auto 0 0' : '0 0 0 auto', width: `max(220px, ${size})` };
}

/** 跟着指针走，松手结束。每帧最多更新一次。 */
function follow(e: ReactPointerEvent<HTMLElement>, step: (dx: number, dy: number) => void) {
  e.preventDefault();
  const el = e.currentTarget;
  el.setPointerCapture(e.pointerId);
  const { clientX, clientY } = e;
  let frame = 0;
  const move = (ev: PointerEvent) => {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => step(ev.clientX - clientX, ev.clientY - clientY));
  };
  const up = (ev: PointerEvent) => {
    cancelAnimationFrame(frame);
    if (ev.type === 'pointerup' && (ev.clientX !== clientX || ev.clientY !== clientY)) step(ev.clientX - clientX, ev.clientY - clientY);
    for (const n of ['pointermove', 'pointerup', 'pointercancel'] as const) el.removeEventListener(n, n === 'pointermove' ? move : up);
  };
  el.addEventListener('pointermove', move);
  el.addEventListener('pointerup', up);
  el.addEventListener('pointercancel', up);
}

/** 起点取屏幕上的实际位置：主窗口变小时显示的与记住的可能不同。 */
function actual(el: Element): { at: Bounds; area: DOMRect } {
  const area = el.parentElement!.getBoundingClientRect();
  const r = el.getBoundingClientRect();
  return { at: { x: r.left - area.left, y: r.top - area.top, w: r.width, h: r.height }, area };
}

export function moveFloat(id: string, e: ReactPointerEvent<HTMLElement>) {
  if (e.button !== 0 || (e.target as Element).closest(INTERACTIVE)) return;
  const { at, area } = actual(e.currentTarget.closest('.tw')!);
  e.currentTarget.closest<HTMLElement>('.tw')!.focus({ preventScroll: true });
  follow(e, (dx, dy) => setUiState(floatKey(id), { ...at, x: Math.round(Math.max(0, Math.min(area.width - 180, at.x + dx))), y: Math.round(Math.max(0, Math.min(area.height - 60, at.y + dy))) }));
}

const DIRS = ['n', 's', 'e', 'w', 'ne', 'nw', 'se', 'sw'] as const;

export function FloatHandles({ id }: { id: string }) {
  const down = (dir: string) => (e: ReactPointerEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    const { at, area } = actual(e.currentTarget.closest('.tw')!);
    follow(e, (dx, dy) => {
      let { x, y, w, h } = at;
      if (dir.includes('e')) w = Math.min(area.width - x, Math.max(MIN.w, at.w + dx));
      if (dir.includes('s')) h = Math.min(area.height - y, Math.max(MIN.h, at.h + dy));
      if (dir.includes('w')) {
        x = Math.max(0, Math.min(at.x + at.w - MIN.w, at.x + dx));
        w = at.x + at.w - x;
      }
      if (dir.includes('n')) {
        y = Math.max(0, Math.min(at.y + at.h - MIN.h, at.y + dy));
        h = at.y + at.h - y;
      }
      setUiState(floatKey(id), { x: Math.round(x), y: Math.round(y), w: Math.round(w), h: Math.round(h) });
    });
  };
  return DIRS.map((d) => <div key={d} className="tw-grip" data-dir={d} onPointerDown={down(d)} />);
}

/** 浮在内容上时朝里的那条边，与停靠时共用一个尺寸。 */
export function OverlayHandle({ edge }: { edge: Edge }) {
  const down = (e: ReactPointerEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    const { at, area } = actual(e.currentTarget.closest('.tw')!);
    follow(e, (dx, dy) => setUiState(SIZE_KEY[edge], clampWeight(edge === 'bottom' ? (at.h - dy) / area.height : (at.w + (edge === 'left' ? dx : -dx)) / area.width)));
  };
  return <div className="tw-grip" data-dir={edge === 'left' ? 'e' : edge === 'right' ? 'w' : 'n'} onPointerDown={down} onDoubleClick={() => setUiState(SIZE_KEY[edge], undefined)} />;
}
