/**
 * 光标闪烁。用 CSS 无限动画的话，图形进程每一帧都要合成一次，光标停在那里就一直占着近一成的 CPU；
 * 改为定时切换，每秒只重绘两次。
 */
import type { Extension } from '@codemirror/state';
import { ViewPlugin, drawSelection } from '@codemirror/view';

const HALF = 530;

export function blinker(show: (on: boolean) => void) {
  let timer = 0;
  const stop = () => {
    clearInterval(timer);
    timer = 0;
    show(true);
  };
  /** 刚获得焦点、刚输入或光标刚移动：先亮着，重新计时。 */
  const restart = () => {
    stop();
    let on = true;
    timer = window.setInterval(() => show((on = !on)), HALF);
  };
  return { stop, restart };
}

/** 带闪烁光标的 drawSelection。 */
export const blinkingSelection = (): Extension => [
  drawSelection({ cursorBlinkRate: 0 }),
  ViewPlugin.define((view) => {
    const b = blinker((on) => {
      const layer = view.scrollDOM.querySelector<HTMLElement>('.cm-cursorLayer');
      if (layer) layer.style.visibility = on ? '' : 'hidden';
    });
    if (view.hasFocus) b.restart();
    return {
      update: (u) => {
        if (u.focusChanged || u.selectionSet || u.docChanged) (view.hasFocus ? b.restart : b.stop)();
      },
      destroy: b.stop,
    };
  }),
];
