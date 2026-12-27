/** 文件编辑器的编码辅助：折叠、成对括号、补全、复制行。差异与提交消息编辑器不启用。 */
import { acceptCompletion, autocompletion, closeBrackets, closeBracketsKeymap, completeAnyWord } from '@codemirror/autocomplete';
import type { CompletionContext, CompletionSource } from '@codemirror/autocomplete';
import { copyLineDown } from '@codemirror/commands';
import { codeFolding, foldAll, foldCode, foldGutter, unfoldAll, unfoldCode } from '@codemirror/language';
import { EditorSelection, EditorState, Facet, Prec } from '@codemirror/state';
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

/** 知道代码含义的补全来源（语言服务器、内置推断）；答得上来时不再列文件里的词。 */
export const semantic = Facet.define<CompletionSource>();
const complete = async (cx: CompletionContext) => {
  for (const source of cx.state.facet(semantic)) {
    const r = await source(cx);
    if (r) return r;
    if (cx.aborted) return null;
  }
  return completeAnyWord(cx);
};

/** 类别标记：与大纲、快速打开用同一套带颜色的字母。 */
const MARKS: Record<string, readonly [string, string]> = {
  class: ['C', 'class'], interface: ['I', 'interface'], enum: ['E', 'enum'], record: ['R', 'record'], struct: ['S', 'struct'], trait: ['T', 'trait'], object: ['O', 'object'], module: ['M', 'module'], namespace: ['M', 'module'],
  type: ['T', 'type'], typeParameter: ['T', 'type'], function: ['ƒ', 'function'], method: ['m', 'method'], constructor: ['m', 'method'] as const, field: ['f', 'field'], property: ['f', 'field'], variable: ['v', 'field'],
  constant: ['c', 'constant'], enumMember: ['c', 'constant'], keyword: ['k', 'keyword'], snippet: ['s', 'keyword'], unit: ['u', 'constant'], value: ['c', 'constant'], file: ['F', 'module'], folder: ['F', 'module'],
};
const mark = (type?: string) => {
  const el = document.createElement('span');
  const m = MARKS[type?.split(' ')[0] ?? ''] as [string, string] | undefined;
  el.className = m ? `sym sym-${m[1]}` : 'sym';
  el.textContent = m?.[0] ?? '';
  return el;
};

export const editing: Extension = [
  folding,
  EditorView.editorAttributes.of({ class: 'ce' }),
  closeBrackets(),
  autocompletion({
    activateOnTypingDelay: 120, maxRenderedOptions: 60, icons: false,
    addToOptions: [{ render: (c) => mark(c.type), position: 20 }],
    optionClass: (c) => (c.type?.includes('deprecated') ? 'ce-deprecated' : ''),
  }),
  // 语言自带的补全之外：懂含义的来源，或者文件里出现过的词。
  EditorState.languageData.of(() => [{ autocomplete: complete }]),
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
