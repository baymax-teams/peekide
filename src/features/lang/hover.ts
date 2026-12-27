/** 鼠标停在名字上时显示类型与说明。正在调试时让位给变量的值。 */
import { hoverTooltip } from '@codemirror/view';
import { rpc } from '@/api/client';
import type { FileId } from '@/api/contract';
import { suspendedHere } from '@/features/debug/editor';
import { markupDom } from './markup';
import { MAX_DOC, placeAt, served } from './store';

export const langHover = (file: FileId) =>
  hoverTooltip(
    async (view, pos) => {
      if (!served(file.path) || view.state.doc.length > MAX_DOC || suspendedHere(file)) return null;
      const word = view.state.wordAt(pos);
      if (!word) return null;
      const r = await rpc('lang.hover', placeAt(file, view.state, pos)).catch(() => null);
      return r && { pos: word.from, end: word.to, above: true, create: () => markupDom(r.markdown) };
    },
    { hoverTime: 500 },
  );
