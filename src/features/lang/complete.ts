/** 补全：先问语言服务器，没有就用内置的类型推断；都没有时由编辑器列出文件里的词。 */
import type { Completion, CompletionContext, CompletionResult } from '@codemirror/autocomplete';
import { insertCompletionText, pickedCompletion } from '@codemirror/autocomplete';
import type { EditorState } from '@codemirror/state';
import type { EditorView } from '@codemirror/view';
import { rpc } from '@/api/client';
import type { FileId, LangEdit, LangItem } from '@/api/contract';
import { currentProject } from '@/state/project';
import { markupDom } from './markup';
import { MAX_DOC, inferable, placeAt, served } from './store';

const WORD = /[\p{L}\p{N}_$]*$/u;
/** 只在这些字符之后，还没输入名字时也要列出来。 */
const TRIGGER = /[.:]$/;

const offset = (s: EditorState, [line, column]: [number, number]) => {
  const l = s.doc.line(Math.min(line + 1, s.doc.lines));
  return Math.min(l.from + column, l.to);
};

/** 要顺带做的改动（自动导入）。这期间正在输入的那一行可能又变了，落在那里的不做。 */
export function extraChanges(state: EditorState, edits: readonly LangEdit[], typing: number) {
  return edits.filter((e) => e.from[0] < state.doc.lines && !(e.from[0] <= typing && e.to[0] >= typing && e.text.trim())).map((e) => ({ from: offset(state, e.from), to: offset(state, e.to), insert: e.text }));
}

function accept(file: FileId, item: LangItem, project: string) {
  return (view: EditorView, completion: Completion, from: number, to: number) => {
    const line = view.state.doc.lineAt(to).number - 1;
    // 服务器给的范围可能比正在输入的词更靠前（`?.` 换成 `!.`）。
    const start = item.edit && item.edit.from[0] === line ? Math.min(from, offset(view.state, item.edit.from)) : from;
    const text = item.edit?.text ?? item.text;
    view.dispatch({ ...insertCompletionText(view.state, text, start, to), annotations: pickedCompletion.of(completion) });
    const add = (edits: readonly LangEdit[]) => {
      const changes = extraChanges(view.state, edits, line);
      if (changes.length) view.dispatch({ changes, userEvent: 'input.complete' });
    };
    if (item.more?.length) add(item.more);
    else void rpc('lang.resolve', { project, file, id: item.id }).then((r) => r?.more.length && view.dom.isConnected && add(r.more), () => {});
  };
}

export function semanticSource(file: FileId) {
  const id = { root: file.root, path: file.path };
  return async (cx: CompletionContext): Promise<CompletionResult | null> => {
    const line = cx.state.doc.lineAt(cx.pos);
    const before = cx.state.sliceDoc(line.from, cx.pos);
    const typed = WORD.exec(before)![0];
    const head = before.slice(0, before.length - typed.length);
    const member = TRIGGER.test(head) && !/\d\.$/.test(head) && !/[^:]:$/.test(head);
    if (!typed && !member && !cx.explicit) return null;
    if (/^\d/.test(typed) || cx.state.doc.length > MAX_DOC) return null;
    const from = cx.pos - typed.length;
    const place = placeAt(id, cx.state, cx.pos);
    if (served(id.path)) {
      const r = await rpc('lang.complete', { ...place, typed, trigger: !typed && member ? head.slice(-1) : undefined }).catch(() => null);
      if (cx.aborted) return null;
      if (r?.items.length) {
        const project = currentProject().id;
        return {
          from,
          // 列表不全时，每多输入一个字都重新问。
          validFor: r.incomplete ? undefined : /^[\p{L}\p{N}_$]*$/u,
          options: r.items.map((i, n) => ({
            label: i.filter || i.label,
            displayLabel: i.label,
            type: i.deprecated ? `${i.kind} deprecated` : i.kind,
            detail: i.detail,
            // 服务器已经排好序。
            boost: 99 - Math.min(n, 198),
            apply: accept(id, i, project),
            info: async () => {
              const d = await rpc('lang.resolve', { project, file: id, id: i.id }).catch(() => null);
              const text = d && [d.detail && !i.detail.includes(d.detail) ? `\`\`\`\n${d.detail}\n\`\`\`` : '', d.markdown].filter(Boolean).join('\n\n');
              return text ? markupDom(text) : null;
            },
          })),
        };
      }
    }
    if (!member || !inferable(id.path)) return null;
    const list = await rpc('search.complete', place).catch(() => []);
    if (cx.aborted || !list.length) return null;
    return {
      from,
      validFor: /^[\p{L}\p{N}_$]*$/u,
      options: list.map((m) => ({ label: m.name, type: m.kind, detail: m.owner, info: () => markupDom(`\`\`\`${id.path.split('.').pop()}\n${m.detail}\n\`\`\``) })),
    };
  };
}
