/** 文件编辑器的编码辅助：折叠、成对括号、补全、复制行。差异与提交消息编辑器不启用。 */
import { acceptCompletion, autocompletion, closeBrackets, closeBracketsKeymap, completeAnyWord } from '@codemirror/autocomplete';
import { copyLineDown } from '@codemirror/commands';
import { codeFolding, foldAll, foldCode, foldGutter, unfoldAll, unfoldCode } from '@codemirror/language';
import { EditorSelection, EditorState, Prec } from '@codemirror/state';
import type { Extension } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';
import type { Command } from '@codemirror/view';
import { tr } from '@/i18n';
import './editing.css';

/** 有选区时复制选区，否则复制整行。 */
const duplicate: Command = (view) => {
  if (view.state.readOnly) return false;
  if (view.state.selection.ranges.every((r) => r.empty)) return copyLineDown(view);
  view.dispatch(
    view.state.changeByRange((r) => {
      const text = view.state.sliceDoc(r.from, r.to);
      return { changes: { from: r.to, insert: text }, range: EditorSelection.range(r.to, r.to + text.length) };
    }),
    { scrollIntoView: true, userEvent: 'input.duplicate' },
  );
  return true;
};

const folding: Extension = [
  codeFolding({
    placeholderDOM(_view, onclick) {
      const el = document.createElement('span');
      el.className = 'ce-folded';
      el.textContent = '…';
      el.title = tr('Click to expand', '点击展开');
      el.onclick = onclick;
      return el;
    },
  }),
  foldGutter({
    markerDOM(open) {
      const el = document.createElement('span');
      el.className = open ? 'ce-fold' : 'ce-fold ce-fold-closed';
      el.title = open ? tr('Collapse', '折叠') : tr('Expand', '展开');
      return el;
    },
  }),
];

export const editing: Extension = [
  folding,
  EditorView.editorAttributes.of({ class: 'ce' }),
  closeBrackets(),
  autocompletion({ activateOnTypingDelay: 120, maxRenderedOptions: 60 }),
  // 语言自带的补全之外，文件里出现过的词都可以补全。
  EditorState.languageData.of(() => [{ autocomplete: completeAnyWord }]),
  Prec.high(
    keymap.of([
      ...closeBracketsKeymap,
      { key: 'Tab', run: acceptCompletion },
      { key: 'Mod-d', run: duplicate, preventDefault: true },
      { mac: 'Mod-Alt-[', win: 'Ctrl-Shift-[', linux: 'Ctrl-Shift-[', run: foldCode, preventDefault: true },
      { mac: 'Mod-Alt-]', win: 'Ctrl-Shift-]', linux: 'Ctrl-Shift-]', run: unfoldCode, preventDefault: true },
    ]),
  ),
];

/** 该编辑器能否折叠代码。 */
export const canFold = (view: EditorView) => view.dom.classList.contains('ce');
export const foldEverything = (view: EditorView, open: boolean) => void (open ? unfoldAll : foldAll)(view);
