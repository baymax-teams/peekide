/** 编辑器里的调试内容：断点列、当前执行行、行尾的变量值、悬停查看。 */
import { StateEffect, StateField } from '@codemirror/state';
import type { Extension, Range } from '@codemirror/state';
import { Decoration, EditorView, ViewPlugin, WidgetType, hoverTooltip } from '@codemirror/view';
import type { DecorationSet } from '@codemirror/view';
import { useEffect, useMemo, useRef } from 'react';
import { rpc } from '@/api/client';
import type { BreakpointState, DebugLanguage, DebugVar, FileId } from '@/api/contract';
import type { FileContext } from '@/app/fileHooks';
import { tr } from '@/i18n';
import { fileKey } from '@/state/changes';
import { currentProject } from '@/state/project';
import { openMenuAt } from '@/ui';
import { redrawGutters } from '@/ui/editor';
import type { GutterCell, GutterSlot } from '@/ui/editor';
import { editBreakpoint } from './BreakpointsDialog';
import { at, control, currentFrame, currentSession, debugLanguage, removePoints, saveBreakpoint, toggleBreakpoint, useDebug } from './store';

// ── 断点位置随编辑移动 ──

interface Mark {
  id: string;
  /** 所在行的开头。 */
  pos: number;
}
const setMarks = StateEffect.define<Mark[]>();
const marksField = StateField.define<Mark[]>({
  create: () => [],
  update(v, t) {
    for (const e of t.effects) if (e.is(setMarks)) return e.value;
    if (!t.docChanged || !v.length) return v;
    // 在行首插入换行时断点跟着原来的内容走。
    return v.map((m) => ({ id: m.id, pos: t.newDoc.lineAt(t.changes.mapPos(m.pos, 1)).from }));
  },
});

export function breakpointIcon(b: BreakpointState): string {
  if (!b.enabled) return 'breakpointOff';
  if (b.log) return 'breakpointLog';
  if (b.bound === false) return 'breakpointPending';
  if (b.bound) return 'breakpointBound';
  return b.condition || b.hits ? 'breakpointCond' : 'breakpoint';
}
export function breakpointTitle(b: BreakpointState): string {
  return [
    tr('Breakpoint', '断点') + (b.enabled ? '' : tr(' (disabled)', '（已停用）')),
    b.condition && tr(`Condition: ${b.condition}`, `条件：${b.condition}`),
    b.log && tr(`Logs: ${b.log}`, `输出：${b.log}`),
    b.hits && tr(`Stops from hit ${b.hits}`, `第 ${b.hits} 次命中起停下`),
    b.bound === false && tr('Not active yet: the code is not loaded, or there is no code here', '尚未生效：代码还没有加载，或附近没有代码'),
    b.actual != null && b.actual !== b.line && tr(`Actually stops at line ${b.actual + 1}`, `实际停在第 ${b.actual + 1} 行`),
  ].filter(Boolean).join('\n');
}

const EMPTY: BreakpointState[] = [];
export function useBreakpointGutter({ file, rev, handle, text }: FileContext): GutterSlot | null {
  const on = !rev && !!debugLanguage(file.path);
  const key = fileKey(file);
  const all = useDebug((s) => (on ? s.breakpoints : EMPTY));
  const mine = useMemo(() => all.filter((b) => fileKey(b.file) === key), [all, key]);
  const muted = useDebug((s) => on && s.muted);

  // 后端记着的行号：收到的，或刚报上去的。
  const known = useRef(new Map<string, number>());
  const lines = mine.map((b) => `${b.id}:${b.line}`).join();
  useEffect(() => {
    if (!on || !handle) return;
    const { state } = handle.view;
    const marks = state.field(marksField, false) ?? [];
    const next = mine.filter((b) => b.line < state.doc.lines).map((b): Mark => {
      // 自己报上去的行号又传回来时，编辑器里的位置只会更新：这期间可能又改了几行。
      const m = known.current.get(b.id) === b.line && marks.find((x) => x.id === b.id);
      return m || { id: b.id, pos: state.doc.line(b.line + 1).from };
    });
    known.current = new Map(mine.map((b) => [b.id, b.line]));
    // 用键盘加的断点没有鼠标移动来触发重画。
    handle.view.dispatch({ effects: [setMarks.of(next), redrawGutters.of(null)] });
  }, [on, handle, lines]);
  // 停止输入后把新行号记下来；还没到时候标签就关了的，关的时候补上。
  const pending = useRef<(() => void) | null>(null);
  useEffect(() => {
    if (!on || !handle || !mine.length) return;
    const project = currentProject().id;
    const report = () => {
      pending.current = null;
      const { state } = handle.view;
      const moved: Record<string, number | null> = {};
      const seen = new Set<number>();
      for (const m of state.field(marksField, false) ?? []) {
        const line = state.doc.lineAt(m.pos).number - 1;
        if (!known.current.has(m.id)) continue;
        // 几行被删掉后断点挤到同一行，只留一个。
        if (seen.has(line)) {
          moved[m.id] = null;
          known.current.delete(m.id);
        } else if (known.current.get(m.id) !== line) {
          moved[m.id] = line;
          known.current.set(m.id, line);
        }
        seen.add(line);
      }
      if (Object.keys(moved).length) void rpc('debug.moveBreakpoints', { project, lines: moved }).catch(() => {});
    };
    pending.current = report;
    const t = setTimeout(report, 500);
    return () => clearTimeout(t);
  }, [text, lines]);
  useEffect(() => () => pending.current?.(), []);

  return useMemo(() => {
    if (!on) return null;
    const find = (view: EditorView, line: number) => {
      const from = view.state.doc.line(line + 1).from;
      const m = view.state.field(marksField, false)?.find((x) => x.pos === from);
      return m && mine.find((b) => b.id === m.id);
    };
    return {
      id: 'breakpoint',
      place: 'before',
      width: 16,
      className: muted ? 'dbg-gutter dbg-muted' : 'dbg-gutter',
      usesHover: true,
      cell: (line, { hovered, view }): GutterCell | null => {
        const b = find(view, line);
        if (b) return { key: `${b.id}:${breakpointIcon(b)}:${breakpointTitle(b)}`, icon: breakpointIcon(b), title: breakpointTitle(b), role: 'button', className: 'dbg-point' };
        return hovered ? { key: 'hover', icon: 'breakpointHover', title: tr('Set a breakpoint', '设置断点'), role: 'button' } : { key: 'none', text: '', role: 'button' };
      },
      onClick: ({ line, event, view }) => {
        const b = find(view, line);
        // Shift+单击：带条件的断点；Alt+单击：停用或启用。
        if (event.altKey && b) return void saveBreakpoint({ ...b, enabled: !b.enabled });
        if (event.shiftKey) return void editBreakpoint(b ?? { id: '', file: { root: file.root, path: file.path }, line, enabled: true });
        void toggleBreakpoint(file, line);
      },
      onContextMenu: ({ line, event, view }) => {
        event.preventDefault();
        const b = find(view, line);
        openMenuAt({ left: event.clientX, right: event.clientX, top: event.clientY, bottom: event.clientY }, b
          ? [
              { text: tr('Edit Breakpoint…', '编辑断点…'), icon: 'edit', run: () => editBreakpoint(b) },
              { text: b.enabled ? tr('Disable', '停用') : tr('Enable', '启用'), run: () => void saveBreakpoint({ ...b, enabled: !b.enabled }) },
              { text: tr('Remove', '删除'), icon: 'delete', run: () => void removePoints([b.id]) },
            ]
          : [
              { text: tr('Add Breakpoint', '添加断点'), icon: 'breakpoint', run: () => void toggleBreakpoint(file, line) },
              { text: tr('Add Conditional Breakpoint…', '添加条件断点…'), run: () => editBreakpoint({ id: '', file: { root: file.root, path: file.path }, line, enabled: true }) },
              { text: tr('Run to This Line', '运行到这一行'), icon: 'runToCursor', disabled: !at(), run: () => control.runTo(file, line) },
            ]);
      },
    } satisfies GutterSlot;
  }, [on, mine, muted, file.root, file.path]);
}

// ── 当前行与行尾的值 ──

class ValueWidget extends WidgetType {
  constructor(readonly text: string) {
    super();
  }
  eq(o: ValueWidget) {
    return o.text === this.text;
  }
  toDOM() {
    const el = document.createElement('span');
    el.className = 'dbg-inline';
    el.textContent = this.text;
    return el;
  }
  // 在它上面点右键，与点在代码上一样。
  ignoreEvent = (e: Event) => e.type !== 'contextmenu';
}
const setHere = StateEffect.define<DecorationSet>();
const hereField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(d, t) {
    d = d.map(t.changes);
    for (const e of t.effects) if (e.is(setHere)) d = e.value;
    return d;
  },
  provide: (f) => EditorView.decorations.from(f),
});

/** 从方法开头到当前行，每行末尾写出这一行里提到的变量现在的值。 */
export function inlineValues(lines: readonly string[], from: number, current: number, vars: readonly Pick<DebugVar, 'name' | 'value' | 'kind'>[], language: DebugLanguage = 'java'): Map<number, string> {
  const by = new Map(vars.filter((v) => (v.kind === 'arg' || v.kind === 'local') && v.value).map((v) => [v.name, v.value.length > 60 ? `${v.value.slice(0, 60)}…` : v.value]));
  const out = new Map<number, string>();
  if (!by.size) return out;
  for (let i = Math.max(from, current - 300); i <= current && i < lines.length; i++) {
    // 单引号在 Java 里是字符，在别处是字符串，去掉都没有影响；在 Rust 里还用来写生命周期，只有成对的单个字符才是字符。
    const quoted = language === 'rust' ? /"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)'|'\w+/g : /"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'/g;
    const code = lines[i].replace(quoted, '""').replace(language === 'python' ? /#.*$/ : /\/\/.*$/, '');
    const seen = new Set<string>();
    for (const m of code.matchAll(/(?<![\w$.])[A-Za-z_$][\w$]*/g)) if (by.has(m[0])) seen.add(m[0]);
    if (seen.size) out.set(i, [...seen].slice(0, 5).map((n) => `${n}: ${by.get(n)}`).join('  '));
  }
  return out;
}

function executionPlugin(file: FileId): Extension {
  const key = fileKey(file);
  return ViewPlugin.fromClass(
    class {
      private off: () => void;
      private turn = 0;
      constructor(readonly view: EditorView) {
        let last = '';
        const check = () => {
          const s = useDebug.getState();
          const f = currentFrame(s);
          const here = f?.file && fileKey(f.file) === key && f.line !== undefined ? `${at(s)!.session}:${at(s)!.stop}:${s.thread}:${s.frame}:${s.version}` : '';
          if (here === last) return;
          last = here;
          void this.paint();
        };
        this.off = useDebug.subscribe(check);
        queueMicrotask(check);
      }
      destroy() {
        this.off();
        this.turn = -1;
      }
      async paint() {
        const turn = ++this.turn;
        const show = (d: DecorationSet) => {
          if (turn === this.turn) this.view.dispatch({ effects: setHere.of(d) });
        };
        const s = useDebug.getState();
        const f = currentFrame(s);
        const a = at(s);
        const { doc } = this.view.state;
        if (!f || !a || !f.file || fileKey(f.file) !== key || f.line === undefined || f.line >= doc.lines) return show(Decoration.none);
        const line = doc.line(f.line + 1);
        const mark = Decoration.line({ class: f.index === 0 ? 'dbg-line' : 'dbg-line dbg-caller' }).range(line.from);
        show(Decoration.set(mark));
        const vars = await rpc('debug.variables', a).catch(() => []);
        if (turn !== this.turn) return;
        const now = this.view.state.doc;
        const values = inlineValues(now.toString().split('\n'), f.from ?? f.line, f.line, vars, debugLanguage(file.path) ?? undefined);
        const list: Range<Decoration>[] = [mark, ...[...values].map(([i, t]) => Decoration.widget({ widget: new ValueWidget(t), side: 1 }).range(now.line(i + 1).to))];
        show(Decoration.set(list, true));
      }
    },
  );
}

/** 光标处的 `a.b.c`；光标在 b 上时只取到 b。 */
export function pathAt(text: string, column: number): { from: number; to: number; text: string } | null {
  const is = (c: string | undefined) => !!c && /[\p{L}\p{N}_$]/u.test(c);
  let to = column;
  while (is(text[to])) to++;
  let from = column;
  while (is(text[from - 1]) || (text[from - 1] === '.' && is(text[from - 2]))) from--;
  const t = text.slice(from, to);
  return t && !/^\d/.test(t) && text[to] !== '(' ? { from, to, text: t } : null;
}

const hover = hoverTooltip(async (view, pos) => {
  const a = at();
  if (!a) return null;
  const l = view.state.doc.lineAt(pos);
  const p = pathAt(l.text, pos - l.from);
  if (!p) return null;
  const v = await rpc('debug.evaluate', { ...a, expression: p.text, pure: true }).catch(() => null);
  if (!v) return null;
  return {
    pos: l.from + p.from, end: l.from + p.to, above: true,
    create: () => {
      const dom = document.createElement('div');
      dom.className = 'dbg-hover';
      const add = (cls: string, text: string) => {
        const e = dom.appendChild(document.createElement('span'));
        e.className = cls;
        e.textContent = text;
      };
      add('dbg-name', p.text);
      add('', ' = ');
      add('dbg-value', v.value.slice(0, 400));
      if (v.type) add('dbg-type', `  ${v.type}`);
      return { dom };
    },
  };
}, { hoverTime: 350 });

export function debugExtension(file: FileId): Extension {
  return [marksField, hereField, executionPlugin(file), hover];
}

/** 这个文件是不是正停在里面。 */
export const suspendedHere = (file: FileId) => {
  const f = currentFrame();
  return !!f?.file && !!currentSession()?.stop && fileKey(f.file) === fileKey(file);
};
