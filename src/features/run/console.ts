/** 运行控制台：把一个会话的输出持续写进编辑器，处理颜色、链接、折叠与上限。 */
import { StateEffect, StateField } from '@codemirror/state';
import type { Extension, Range } from '@codemirror/state';
import { Decoration, EditorView, ViewPlugin, WidgetType } from '@codemirror/view';
import type { DecorationSet, ViewUpdate } from '@codemirror/view';
import { rpc } from '@/api/client';
import type { ConsolePage, FileId, RunSession } from '@/api/contract';
import { tr } from '@/i18n';
import { services } from '@/services';
import { currentProject } from '@/state/project';
import { openExternal } from '@/ui';
import { AnsiText } from './ansi';
import type { Span } from './ansi';
import { findLinks, foldFrames, isFrame } from './links';
import type { Link } from './links';
import { noteText } from './text';

/** 超过上限时从开头裁掉一截。 */
const MAX_CHARS = 6_000_000;
const TRIM_TO = 5_000_000;
/** 补读积压的内容最多花这么久（毫秒），之后先显示出来：程序可能刷得比我们读得快。 */
const CATCH_UP = 3000;

const BASE = { out: '', err: 'rc-err', info: 'rc-info' } as const;
interface Part {
  text: string;
  stream: keyof typeof BASE;
}

// ── 样式 ──

const addSpans = StateEffect.define<{ from: number; spans: Span[] }>();
const marks = new Map<string, Decoration>();
const mark = (cls: string) => {
  let d = marks.get(cls);
  if (!d) marks.set(cls, (d = Decoration.mark({ class: cls })));
  return d;
};
const spansField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(set, t) {
    let s = set.map(t.changes);
    for (const e of t.effects)
      if (e.is(addSpans)) s = s.update({ filterFrom: e.value.from, filter: (from) => from < e.value.from, add: e.value.spans.map((x) => mark(x.cls).range(x.from, x.to)) });
    return s;
  },
  provide: (f) => EditorView.decorations.from(f),
});

// ── 折叠 ──

const setFolds = StateEffect.define<{ from: number; ranges: [number, number, number][] }>();
const openFold = StateEffect.define<number>();
const clearFolds = StateEffect.define<null>();

class FoldWidget extends WidgetType {
  constructor(readonly count: number) {
    super();
  }
  eq(o: FoldWidget) {
    return o.count === this.count;
  }
  toDOM(view: EditorView) {
    const el = document.createElement('span');
    el.className = 'rc-fold';
    el.textContent = tr(`<${this.count} internal lines>`, `<${this.count} 行内部调用>`);
    el.title = tr('Click to expand', '点击展开');
    el.onmousedown = (e) => {
      e.preventDefault();
      view.dispatch({ effects: openFold.of(view.posAtDOM(el)) });
    };
    return el;
  }
  ignoreEvent = () => true;
}
const foldsField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(set, t) {
    let s = set.map(t.changes);
    for (const e of t.effects) {
      if (e.is(setFolds)) {
        const add: Range<Decoration>[] = e.value.ranges.map(([a, b, n]) => Decoration.replace({ widget: new FoldWidget(n) }).range(a, b));
        s = s.update({ filterFrom: e.value.from, filter: (from) => from < e.value.from, add });
      } else if (e.is(openFold)) s = s.update({ filter: (from, to) => !(from <= e.value && e.value <= to) });
      else if (e.is(clearFolds)) s = Decoration.none;
    }
    return s;
  },
  provide: (f) => [EditorView.decorations.from(f), EditorView.atomicRanges.of((v) => v.state.field(f))],
});

// ── 链接 ──

/** 名称 → 项目里的文件；null 为确认过不存在。 */
class Locator {
  private known = new Map<string, FileId | null>();
  private wanted = new Set<string>();
  private timer: ReturnType<typeof setTimeout> | undefined;
  onFound: () => void = () => {};
  constructor(private cwd: string | undefined) {}

  get(name: string): FileId | null | undefined {
    const v = this.known.get(name);
    if (v === undefined) {
      this.wanted.add(name);
      this.timer ??= setTimeout(() => void this.ask(), 60);
    }
    return v;
  }
  async ask(): Promise<void> {
    this.timer = undefined;
    const names = [...this.wanted].slice(0, 500);
    names.forEach((n) => this.wanted.delete(n));
    if (!names.length) return;
    try {
      const list = await rpc('files.locate', { project: currentProject().id, cwd: this.cwd, names });
      names.forEach((n, i) => this.known.set(n, list[i]));
    } catch {
      names.forEach((n) => this.known.set(n, null));
    }
    if (this.wanted.size) this.timer ??= setTimeout(() => void this.ask(), 60);
    this.onFound();
  }
  /** 一批名称全部有了结论之后返回。 */
  async settle(names: Iterable<string>): Promise<void> {
    for (const n of names) this.get(n);
    clearTimeout(this.timer);
    while (this.wanted.size) await this.ask();
  }
}

const relink = StateEffect.define<null>();
const LINK = Decoration.mark({ class: 'rc-link' });

function linksPlugin(locator: Locator): Extension {
  const build = (view: EditorView): DecorationSet => {
    const out: Range<Decoration>[] = [];
    for (const { from, to } of view.visibleRanges)
      for (let pos = from; pos <= to; ) {
        const line = view.state.doc.lineAt(pos);
        for (const l of findLinks(line.text)) if (l.kind === 'url' || locator.get(l.file)) out.push(LINK.range(line.from + l.from, line.from + l.to));
        pos = line.to + 1;
      }
    return Decoration.set(out, true);
  };
  const at = (view: EditorView, e: MouseEvent): Link | null => {
    if (!(e.target as Element).closest?.('.rc-link')) return null;
    const pos = view.posAtCoords({ x: e.clientX, y: e.clientY });
    if (pos === null) return null;
    const line = view.state.doc.lineAt(pos);
    return findLinks(line.text).find((l) => line.from + l.from <= pos && pos <= line.from + l.to) ?? null;
  };
  let pressed: { link: Link; x: number; y: number } | null = null;
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(readonly view: EditorView) {
        this.decorations = build(view);
        locator.onFound = () => view.dispatch({ effects: relink.of(null) });
      }
      update(u: ViewUpdate) {
        if (u.docChanged || u.viewportChanged || u.transactions.some((t) => t.effects.some((e) => e.is(relink)))) this.decorations = build(u.view);
      }
      destroy() {
        locator.onFound = () => {};
      }
    },
    {
      decorations: (v) => v.decorations,
      eventHandlers: {
        // 按下时就认定是哪个链接：输出还在滚动，松开时鼠标下面可能已是别的内容。
        mousedown(e, view) {
          const link = e.button === 0 ? at(view, e) : null;
          pressed = link && { link, x: e.clientX, y: e.clientY };
          return false;
        },
        click(e) {
          // 拖选文字时不跳转。
          if (!pressed || Math.hypot(e.clientX - pressed.x, e.clientY - pressed.y) > 4) return false;
          const l = pressed.link;
          e.preventDefault();
          if (l.kind === 'url') void openExternal(l.url);
          else {
            const f = locator.get(l.file);
            if (f) services.openFile({ ref: { kind: 'worktree', ...f }, line: l.line });
          }
          return true;
        },
      },
    },
  );
}

/** 只把文件名变成链接的扩展，供不属于会话的文字使用。 */
export const linksOnly = (): Extension => [linksPlugin(new Locator(undefined)), EditorView.editorAttributes.of({ class: 'rc-editor' })];

// ── 会话 ──

/** 一个会话的控制台。显示时才读取；隐藏期间输出留在后端，再次显示时接着读。 */
export class RunConsole {
  readonly extension: Extension;
  private view: EditorView | null = null;
  private ansi = new AnsiText();
  private next = 0;
  private reading = false;
  private live = false;
  private finished = false;
  private folded = 0;
  private locator: Locator;
  private folding = true;
  /** 鼠标按着的时候不自动滚动，否则点一下也会变成选中一大段。 */
  private held = false;
  paused = false;
  /** 停在末尾时跟随新内容。 */
  follow = true;
  onFollow: (on: boolean) => void = () => {};

  constructor(readonly session: RunSession) {
    this.locator = new Locator(session.config.cwd);
    this.extension = [spansField, foldsField, linksPlugin(this.locator), EditorView.editorAttributes.of({ class: 'rc-editor' }), EditorView.domEventHandlers({ mousedown: () => this.hold() })];
  }

  attach(view: EditorView) {
    this.view = view;
    // 编辑器重建后从头再读一遍；内容都还在后端。
    this.ansi = new AnsiText();
    this.next = 0;
    this.folded = 0;
    this.finished = false;
    const el = view.scrollDOM;
    let last = el.scrollTop;
    el.addEventListener(
      'scroll',
      () => {
        const bottom = el.scrollTop + el.clientHeight >= el.scrollHeight - 24;
        // 内容变高也会触发滚动事件；只有用户往上翻才停止跟随。
        if (bottom) this.setFollow(true);
        else if (el.scrollTop < last - 1) this.setFollow(false);
        last = el.scrollTop;
      },
      { passive: true },
    );
    // 正在显示时换了编辑器（例如旁边多出测试结果），接着读。
    if (this.live) void this.pump();
  }
  detach() {
    this.view = null;
  }

  /** 是否正在显示。 */
  show(on: boolean) {
    this.live = on;
    if (on) void this.pump();
  }
  setPaused(on: boolean) {
    this.paused = on;
    if (!on) void this.pump();
  }
  setFollow(on: boolean) {
    if (this.follow === on) return;
    this.follow = on;
    this.onFollow(on);
  }
  setFolding(on: boolean) {
    this.folding = on;
    this.folded = 0;
    this.view?.dispatch({ effects: clearFolds.of(null) });
    if (on) void this.fold();
  }
  toEnd() {
    this.setFollow(true);
    this.scroll();
  }
  async clear() {
    await rpc('run.clear', { session: this.session.id });
    const v = this.view;
    if (!v) return;
    this.ansi = new AnsiText();
    this.folded = 0;
    v.dispatch({ changes: { from: 0, to: v.state.doc.length }, effects: [clearFolds.of(null)], userEvent: 'external' });
  }

  private hold() {
    this.held = true;
    const release = () => {
      this.held = false;
      if (this.follow) this.scroll();
    };
    window.addEventListener('mouseup', release, { once: true });
    return false;
  }
  private scroll() {
    const el = this.view?.scrollDOM;
    if (!el || this.held) return;
    el.scrollTop = el.scrollHeight;
    // 真实行高要到下一次测量才确定，总高度随之变化，再补一次。
    requestAnimationFrame(() => this.follow && !this.held && this.view && (el.scrollTop = el.scrollHeight));
  }

  /** 串行读取：上一次返回之前不发下一次。 */
  private async pump() {
    if (this.reading || this.finished) return;
    this.reading = true;
    try {
      while (this.live && !this.paused && this.view) {
        const view = this.view;
        const page = await rpc('run.read', { session: this.session.id, from: this.next, wait: true });
        if (view !== this.view) break;
        // 暂停期间到达的内容不显示；位置没有前进，恢复后会重新取到。
        if (this.paused) break;
        const parts = await this.catchUp(page);
        if (view !== this.view || this.paused) break;
        if (parts.length) this.append(parts);
        this.next = parts.next;
        if (page.chunks.length) void this.fold();
        else if (page.ended) {
          this.finished = true;
          break;
        }
      }
    } catch {
      // 会话已被移除。
    } finally {
      this.reading = false;
    }
    if (this.live && !this.paused && !this.finished && this.view) setTimeout(() => void this.pump(), 200);
  }

  /** 换回项目、重新打开窗口时积压着全部输出：读齐了一次显示，直接停在末尾，不能让人看着它从头滚一遍。 */
  private async catchUp(page: ConsolePage) {
    const parts: Part[] & { next: number } = Object.assign([], { next: this.next });
    const until = performance.now() + CATCH_UP;
    for (let p = page; ; p = await rpc('run.read', { session: this.session.id, from: p.next })) {
      if (p.truncated && parts.next > 0) parts.push({ text: `\n… ${tr('some output was skipped', '部分输出已略过')} …\n`, stream: 'info' });
      for (const c of p.chunks) {
        const text = c.stream === 'info' ? noteText(c.text) : c.text;
        const last = parts[parts.length - 1];
        if (last?.stream === c.stream) last.text += text;
        else parts.push({ text, stream: c.stream });
      }
      parts.next = p.next;
      if (p.next >= p.end || !p.chunks.length || performance.now() > until || !this.live || this.paused) return parts;
    }
  }

  private append(parts: readonly Part[]) {
    const v = this.view!;
    // 每一段只会改写上一段的最后一行，拼成一次改动。
    const text: string[] = [];
    const spans: Span[] = [];
    let from = -1;
    let last = { from: 0, text: '' };
    for (const p of parts) {
      const u = this.ansi.feed(p.text, BASE[p.stream]);
      if (from < 0) from = u.from;
      else text.push(last.text.slice(0, u.from - last.from));
      while (spans.length && spans[spans.length - 1].from >= u.from) spans.pop();
      for (const s of u.spans) spans.push(s);
      last = u;
    }
    text.push(last.text);
    v.dispatch({ changes: { from, to: v.state.doc.length, insert: text.join('') }, effects: addSpans.of({ from, spans }), userEvent: 'external' });
    const { doc } = v.state;
    if (doc.length > MAX_CHARS) {
      const cut = doc.lineAt(doc.length - TRIM_TO).from;
      this.ansi.shift(cut);
      this.folded = Math.max(0, this.folded - cut);
      v.dispatch({ changes: { from: 0, to: cut }, userEvent: 'external' });
    }
    if (this.follow) this.scroll();
  }

  /** 折叠新出现的框架调用。要先知道哪些帧属于项目，所以稍晚于输出本身。 */
  private async fold() {
    const v = this.view;
    if (!v || !this.folding) return;
    const { doc } = v.state;
    let first = doc.lineAt(Math.min(this.folded, doc.length)).number;
    // 往回找到这段堆栈的开头，前后两批才能连在一起判断。
    while (first > 1 && isFrame(doc.line(first).text)) first--;
    const lines: string[] = [];
    for (let i = first; i <= doc.lines; i++) lines.push(doc.line(i).text);
    if (!lines.some(isFrame)) {
      this.folded = doc.line(doc.lines).from;
      return;
    }
    const nameOf = (l: string) => {
      const x = findLinks(l)[0];
      return x?.kind === 'file' && x.frame ? x.file : null;
    };
    await this.locator.settle(new Set(lines.map(nameOf).filter((n) => n !== null)));
    if (this.view !== v || !this.folding) return;
    const now = v.state.doc;
    // 等待期间又有新内容或被清空：以现在的为准重来。
    if (now.lines < doc.lines || now.line(first).text !== lines[0]) return;
    const own = (l: string) => {
      const n = nameOf(l);
      return !!n && !!this.locator.get(n);
    };
    const ranges = foldFrames(lines, first, own).map((r): [number, number, number] => [now.line(r.first).from, now.line(r.last).to, r.last - r.first + 1]);
    this.folded = now.line(Math.min(doc.lines, now.lines)).from;
    v.dispatch({ effects: setFolds.of({ from: now.line(first).from, ranges }) });
    if (this.follow) this.scroll();
  }
}

