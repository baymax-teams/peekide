/** 跳到定义：按住 Ctrl 单击、Ctrl+B，以及查找用法。 */
import { StateEffect, StateField } from '@codemirror/state';
import type { Extension } from '@codemirror/state';
import { Decoration, EditorView, ViewPlugin } from '@codemirror/view';
import type { DecorationSet } from '@codemirror/view';
import { rpc } from '@/api/client';
import type { FileId, LangTarget, SymbolHit } from '@/api/contract';
import { inferable, languageName, placeAt, served, serverOf } from '@/features/lang/store';
import { tr } from '@/i18n';
import { isMac } from '@/platform';
import { services } from '@/services';
import { notify, notifyError } from '@/state/notifications';

import { choose } from '@/ui';
import { symbolItem } from './QuickOpen';
import { jump } from './nav';
import { openSearch, setQuery, showUsages } from './store';

export interface Word {
  from: number;
  to: number;
  text: string;
  /** 点号前面的部分。 */
  qualifier?: string;
}

const KEYWORD = /^(if|else|for|while|do|switch|case|return|break|continue|new|this|super|null|true|false|undefined|void|int|long|boolean|double|float|char|byte|short|class|interface|enum|public|private|protected|static|final|const|let|var|function|def|fn|func|import|package|from|as|in|of|try|catch|finally|throw|throws|async|await|export|default|extends|implements|None|True|False|self|not|and|or|is|pub|mod|use|impl|struct|trait|type|match|mut|ref)$/;

export function wordAt(text: string, column: number): Word | null {
  const is = (c: string | undefined) => !!c && /[\p{L}\p{N}_$]/u.test(c);
  let a = column;
  let b = column;
  while (is(text[a - 1])) a--;
  while (is(text[b])) b++;
  const word = text.slice(a, b);
  if (!word || /^\d/.test(word) || KEYWORD.test(word)) return null;
  const q = /([\p{L}\p{N}_$]+)(?:\(\))?\s*(?:\?\.|\.|->|::)\s*$/u.exec(text.slice(0, a))?.[1];
  return { from: a, to: b, text: word, ...(q && q !== 'this' && q !== 'self' ? { qualifier: q } : null) };
}

const wordOf = (view: EditorView, pos: number): Word | null => {
  const l = view.state.doc.lineAt(pos);
  const w = l.length < 5000 ? wordAt(l.text, pos - l.from) : null;
  return w && { ...w, from: l.from + w.from, to: l.from + w.to };
};

/**
 * 等结果的时候用户又按了键、点了别处，就当他不要了。语言服务器可能要等上十来秒，迟到的跳转会抢走焦点，
 * 正在别处打的字就落进代码里。返回的函数只能调用一次。
 */
export function watchLeaving(): () => boolean {
  let left = false;
  const note = (e: Event) => {
    if (e instanceof KeyboardEvent && (e.repeat || ['Control', 'Meta', 'Alt', 'Shift'].includes(e.key))) return;
    left = true;
  };
  const kinds = ['keydown', 'pointerdown'] as const;
  // 触发这次跳转的那次按键已经过了捕获阶段，不会算进来。
  for (const k of kinds) window.addEventListener(k, note, true);
  return () => {
    for (const k of kinds) window.removeEventListener(k, note, true);
    return left;
  };
}

export async function goToDefinition(file: FileId, view: EditorView, pos = view.state.selection.main.head): Promise<void> {
  const w = wordOf(view, pos);
  if (!w) return;
  // 位置取词的开头，点在词的末尾也算。
  const place = placeAt(file, view.state, w.from);
  const { line } = place;
  if (served(file.path)) {
    const left = watchLeaving();
    const exact = await rpc('lang.definition', place).catch(() => null);
    if (left()) return;
    const away = exact?.filter((t) => t.line !== line || t.file.path !== file.path || t.file.root !== file.root);
    // 光标就在定义上：找用法。
    if (exact?.length && !away!.length) return usagesAt(file, view, pos);
    if (away?.length) {
      const t = away.length === 1 ? away[0] : await pickTarget(away, w.text);
      if (t) jump(t.file, t.line, t.column, t.external);
      return;
    }
  }
  const server = serverOf(file.path);
  if (server && !inferable(file.path) && !served(file.path)) {
    // 没有内置的推断，只能靠语言服务器。
    const name = languageName(server);
    notify({ key: 'definition', content: tr(`Turn on code understanding for ${name} to go to definitions`, `要先打开 ${name} 的代码理解才能跳到定义`), actions: [{ text: tr('Settings…', '设置…'), run: () => services.openSettings('lang') }] });
    return;
  }
  let list: SymbolHit[];
  try {
    list = await rpc('search.definition', { ...place, name: w.text, qualifier: w.qualifier });
  } catch (e) {
    notifyError(tr('Go to Definition', '跳到定义'), e);
    return;
  }
  const self = (s: SymbolHit) => s.file.root === file.root && s.file.path === file.path && s.line === line;
  // 光标就在定义上：改为列出别处的同名定义，没有就找用法。
  const others = list.filter((s) => !self(s));
  if (!others.length) {
    if (list.length) findUsages(w.text);
    else notify({ key: 'definition', content: tr(`No definition of “${w.text}” was found in the project`, `项目里没有找到“${w.text}”的定义`) });
    return;
  }
  const sure = others.length === 1 || (others.length === list.length && others[0].score - others[1].score >= 30);
  const to = sure ? others[0] : await pick(others, tr(`Definitions of “${w.text}”`, `“${w.text}”的定义`));
  if (to) jump(to.file, to.line, to.column);
}

async function pick(list: SymbolHit[], title: string): Promise<SymbolHit | undefined> {
  const i = await choose<number>({ title, items: list.map((s, value) => ({ ...symbolItem(s), value, children: undefined })), minWidth: 480, maxRows: 14 });
  return i === undefined ? undefined : list[i];
}

async function pickTarget(list: LangTarget[], name: string): Promise<LangTarget | undefined> {
  const i = await choose<number>({ title: tr(`Definitions of “${name}”`, `“${name}”的定义`), items: list.map((t, value) => ({ value, text: t.text.trim() || t.file.path, trailing: `${t.file.path.split('/').pop()}:${t.line + 1}` })), minWidth: 480, maxRows: 14 });
  return i === undefined ? undefined : list[i];
}

/** 有语言服务器时只列真正用到它的地方，否则按名字全文查找。 */
export async function usagesAt(file: FileId, view: EditorView, pos = view.state.selection.main.head): Promise<void> {
  const w = wordOf(view, pos);
  if (!w) return;
  if (served(file.path)) {
    const left = watchLeaving();
    const list = await rpc('lang.references', placeAt(file, view.state, w.from)).catch(() => null);
    if (left()) return;
    if (list?.length) return showUsages(w.text, list);
  }
  findUsages(w.text);
}

export function findUsages(name: string) {
  setQuery({ caseSensitive: true, words: true, regex: false });
  openSearch({ text: name, dir: null, replace: false });
}

// ── 按住 Ctrl 时的下划线 ──

const setHover = StateEffect.define<{ from: number; to: number } | null>();
const hoverField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(d, t) {
    d = d.map(t.changes);
    for (const e of t.effects) if (e.is(setHover)) d = e.value ? Decoration.set(Decoration.mark({ class: 'def-link' }).range(e.value.from, e.value.to)) : Decoration.none;
    return d;
  },
  provide: (f) => EditorView.decorations.from(f),
});
const held = (e: MouseEvent | KeyboardEvent) => (isMac ? e.metaKey : e.ctrlKey) && !e.altKey && !e.shiftKey;

export function definitionLinks(file: FileId): Extension {
  const plugin = ViewPlugin.fromClass(
    class {
      private at = -1;
      private x = 0;
      private y = 0;
      constructor(readonly view: EditorView) {
        window.addEventListener('keydown', this.key);
        window.addEventListener('keyup', this.key);
        window.addEventListener('blur', this.clear);
      }
      destroy() {
        window.removeEventListener('keydown', this.key);
        window.removeEventListener('keyup', this.key);
        window.removeEventListener('blur', this.clear);
      }
      key = (e: KeyboardEvent) => {
        if (e.key !== (isMac ? 'Meta' : 'Control')) return;
        if (e.type === 'keydown' && this.view.contentDOM.matches(':hover')) this.mark(this.x, this.y);
        else this.clear();
      };
      clear = () => {
        if (this.at < 0) return;
        this.at = -1;
        this.view.dispatch({ effects: setHover.of(null) });
      };
      move(e: MouseEvent) {
        this.x = e.clientX;
        this.y = e.clientY;
        if (held(e)) this.mark(e.clientX, e.clientY);
        else this.clear();
      }
      mark(x: number, y: number) {
        const pos = this.view.posAtCoords({ x, y });
        const w = pos === null ? null : wordOf(this.view, pos);
        if (!w) return this.clear();
        if (w.from === this.at) return;
        this.at = w.from;
        this.view.dispatch({ effects: setHover.of(w) });
      }
    },
    {
      eventHandlers: {
        mousemove(e) {
          this.move(e);
        },
        mouseleave() {
          this.clear();
        },
        mousedown(e, view) {
          if (e.button !== 0 || !held(e)) return false;
          const pos = view.posAtCoords({ x: e.clientX, y: e.clientY });
          if (pos === null || !wordOf(view, pos)) return false;
          e.preventDefault();
          this.clear();
          view.dispatch({ selection: { anchor: pos } });
          void goToDefinition(file, view, pos);
          return true;
        },
      },
    },
  );
  // 多光标改用 Alt+Shift+单击，与 IDEA 一致；Ctrl+单击留给跳转。
  return [hoverField, plugin, EditorView.clickAddsSelectionRange.of((e) => e.altKey && e.shiftKey)];
}
