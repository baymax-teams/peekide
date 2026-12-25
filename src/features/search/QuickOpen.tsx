/** 快速打开：按名字找文件、定义与操作。不输入内容时列出最近的文件。 */
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent, ReactNode } from 'react';
import { flushSync } from 'react-dom';
import { rpc } from '@/api/client';
import type { FileId, SymbolHit } from '@/api/contract';
import { currentFile } from '@/app/actions/git';
import { actionItems, runActionItem } from '@/app/findAction';
import { pickFile } from '@/app/pickers';
import { tr } from '@/i18n';
import { jump } from './nav';
import { fileKey } from '@/state/changes';
import { useProject } from '@/state/project';
import { Popup, cx, fileIcon, match } from '@/ui';
import type { ListItem, Range } from '@/ui';
import { Icon } from '@/ui/Icon';
import { filterItems } from '@/ui/ListPopup';
import { PopupList, moveActive } from '@/ui/PopupList';
import type { ShownItem } from '@/ui/PopupList';
import { PLAIN_INPUT } from '@/ui/TextField';
import { openOverlay } from '@/ui/overlays';
import { SymbolIcon } from './symbolIcon';
import { recentFiles } from './recent';
import './search.css';

export type QuickMode = 'all' | 'files' | 'symbols' | 'actions' | 'recent';
type Value = { file: FileId; line?: number; column?: number } | { action: string };

const nameOf = (p: string) => p.split('/').pop()!;
const dirOf = (p: string) => p.split('/').slice(0, -1).join('/');

/** 相邻的命中位置合成区间。 */
export function toRanges(positions: readonly number[]): Range[] {
  const out: Range[] = [];
  for (const p of positions) {
    const l = out[out.length - 1];
    if (l && l[1] === p) l[1] = p + 1;
    else out.push([p, p + 1]);
  }
  return out;
}

/** `Foo.java:12` 或从日志里复制来的 `Foo.java(12)`：打开后跳到该行（转为 0 起）。 */
export function splitLine(q: string): { name: string; line?: number } {
  const m = /^(.*?)(?::(\d+)(?::\d+)?|\((\d+)(?:,\d+)?\))\s*$/.exec(q);
  return m && m[1] ? { name: m[1], line: Math.max(0, Number(m[2] ?? m[3]) - 1) } : { name: q };
}

const fileItem = (f: FileId, line?: number): ListItem<Value> => ({ value: { file: { root: f.root, path: f.path }, line }, text: nameOf(f.path), icon: fileIcon(f.path), secondary: dirOf(f.path), secondaryIsPath: true });

export const symbolItem = (s: SymbolHit): ListItem<Value> => ({
  value: { file: s.file, line: s.line, column: s.column },
  text: s.name,
  iconNode: <SymbolIcon kind={s.kind} />,
  secondary: s.container && s.container !== s.name ? s.container : undefined,
  trailing: `${s.file.path.split('/').slice(-2).join('/')}:${s.line + 1}`,
});

export function go(v: Value) {
  if ('action' in v) runActionItem(v.action);
  else jump(v.file, v.line, v.column);
}

function QuickOpen({ mode: first, actions, pick: title, onBrowse, onClose }: { mode: QuickMode; actions: ListItem<string>[]; /** 只挑选一个文件，不打开；文字为用途说明。 */ pick?: string; onBrowse?: () => void; onClose: (v?: Value) => void }) {
  const [mode, setMode] = useState(first);
  const [query, setQuery] = useState('');
  const [found, setFound] = useState<{ query: string; mode: QuickMode; items: ShownItem<Value>[] } | null>(null);
  const [active, setActive] = useState(0);
  const id = useId();
  const [anchor] = useState(() => {
    const left = Math.max(40, (window.innerWidth - 680) / 2);
    return { left, right: left, top: Math.round(window.innerHeight * 0.14), bottom: Math.round(window.innerHeight * 0.14) };
  });
  const recent = useMemo(recentFiles, []);
  const project = useProject((s) => s.project?.id);
  const q = query.trim();

  // 本地就有的先列出来，文件与定义由后端查。
  const local = useMemo((): ShownItem<Value>[] => {
    const wrap = (l: ShownItem<string>[]) => l.map(({ item, ranges }): ShownItem<Value> => ({ item: { ...item, value: { action: item.value } } as ListItem<Value>, ranges }));
    if (mode === 'actions') return wrap(filterItems(actions, q));
    if (mode === 'symbols') return [];
    const { name, line } = splitLine(q);
    const here = currentFile();
    // 当前文件排到最后：打开后直接回车就能回到上一个文件。
    const files = [...recent.filter((f) => !here || fileKey(f) !== fileKey(here)), ...recent.filter((f) => here && fileKey(f) === fileKey(here))];
    const out: ShownItem<Value>[] = [];
    for (const f of files) {
      const m = name && match(name, nameOf(f.path));
      if (!name || m) out.push({ item: fileItem(f, line), ranges: m ? m.ranges : undefined });
    }
    const shown = q && mode !== 'recent' ? out.slice(0, 5) : out;
    if (shown.length) shown[0] = { ...shown[0], item: { ...shown[0].item, separatorAbove: tr('Recent Files', '最近的文件') } };
    return shown;
  }, [mode, q, actions]);

  const remote = q !== '' && project && (mode === 'all' || mode === 'files' || mode === 'symbols');
  useEffect(() => {
    setActive(0);
    if (!remote) return setFound(null);
    let live = true;
    const t = setTimeout(async () => {
      const { name, line } = splitLine(q);
      const none = () => [] as never[];
      const [files, symbols] = await Promise.all([
        mode === 'symbols' ? [] : rpc('search.files', { project, query: name, limit: mode === 'all' ? 12 : 100 }).catch(none),
        mode === 'files' || /[/\\]/.test(q) ? [] : rpc('search.symbols', { project, query: q, limit: mode === 'all' ? 12 : 100 }).catch(none),
      ]);
      if (!live) return;
      const section = (title: string, l: ShownItem<Value>[]) => (l.length && mode === 'all' ? [{ ...l[0], item: { ...l[0].item, separatorAbove: title } }, ...l.slice(1)] : l);
      const items = [
        ...section(tr('Files', '文件'), files.map((f) => ({ item: fileItem(f, line), ranges: f.inPath ? undefined : toRanges(f.positions) }))),
        ...section(tr('Symbols', '定义'), symbols.map((s) => ({ item: symbolItem(s), ranges: toRanges(s.positions) }))),
      ];
      if (mode === 'all') items.push(...section(tr('Actions', '操作'), filterItems(actions, q).slice(0, 8).map(({ item, ranges }) => ({ item: { ...item, value: { action: item.value } } as ListItem<Value>, ranges }))));
      setFound({ query: q, mode, items });
    }, 60);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [q, mode, project]);

  const shown = useMemo(() => {
    const more = remote && found?.mode === mode ? found.items : [];
    const has = new Set(more.map((s) => ('file' in s.item.value ? fileKey(s.item.value.file) : '')));
    // 查到的结果里已经有的，不在“最近”里再列一次。
    const mine = remote ? local.filter((s) => !('file' in s.item.value) || !has.has(fileKey(s.item.value.file))) : local;
    if (mine.length && remote && !mine[0].item.separatorAbove) mine[0] = { ...mine[0], item: { ...mine[0].item, separatorAbove: tr('Recent Files', '最近的文件') } };
    return remote ? [...more, ...mine] : mine;
  }, [local, found, remote, mode]);

  const all: [QuickMode, string][] = [['all', tr('All', '全部')], ['files', tr('Files', '文件')], ['symbols', tr('Symbols', '定义')], ['actions', tr('Actions', '操作')], ['recent', tr('Recent', '最近')]];
  const tabs = title ? all.filter((t) => t[0] === 'files' || t[0] === 'recent') : all;
  const pick = (i: number) => {
    const item = shown[i]?.item;
    if (item && !item.disabled) onClose(item.value);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return;
    const move = (d: 1 | -1, step = 1) => setActive(moveActive(shown, active, d, step));
    if (e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowUp') move(-1);
    else if (e.key === 'PageDown') move(1, 14);
    else if (e.key === 'PageUp') move(-1, 14);
    else if (e.key === 'Enter') {
      // 打完字立刻回车时结果可能还没到，等到了再选第一项。
      if (waiting) entered.current = true;
      else pick(active);
    }
    else if (e.key === 'Tab') {
      const i = tabs.findIndex((t) => t[0] === mode);
      setMode(tabs[(i + (e.shiftKey ? tabs.length - 1 : 1)) % tabs.length][0]);
    } else return;
    e.preventDefault();
    e.nativeEvent.stopPropagation();
  };
  const waiting = remote && (found?.query !== q || found.mode !== mode);
  const entered = useRef(false);
  useEffect(() => {
    if (waiting || !entered.current) return;
    entered.current = false;
    pick(0);
  }, [waiting]);
  const hint: Record<QuickMode, string> = {
    all: tr('Type a file, class, method or action name', '输入文件、类、方法或操作的名称'),
    files: tr('Type a file name; name:12 goes to line 12', '输入文件名；“名称:12”跳到第 12 行'),
    symbols: tr('Type a class or method name; Class.method narrows it', '输入类或方法名；可写成“类.方法”'),
    actions: tr('Type action name', '输入操作名称'),
    recent: tr('Filter recent files', '筛选最近的文件'),
  };
  let empty: ReactNode = null;
  if (!shown.length && !waiting) empty = q || mode === 'recent' ? tr('Nothing found', '未找到') : hint[mode];

  return (
    // 顶边固定：结果多少不一时搜索框不会跳动。
    <Popup anchor={anchor} placement="bottom-start" className="lpopup qopen" aria-label={tr('Quick Open', '快速打开')} onClose={() => onClose()}>
      <div className="lpopup-body" onKeyDown={onKeyDown}>
        <div className="qopen-tabs" role="tablist">
          {tabs.map(([k, text]) => (
            <button key={k} type="button" role="tab" tabIndex={-1} aria-selected={k === mode} className={cx('qopen-tab', k === mode && 'qopen-on')} onMouseDown={(e) => e.preventDefault()} onClick={() => setMode(k)}>{text}</button>
          ))}
          {title && <span className="qopen-title">{title}</span>}
          {onBrowse && <button type="button" tabIndex={-1} className="qopen-tab" onMouseDown={(e) => e.preventDefault()} onClick={onBrowse}>{tr('Browse…', '浏览…')}</button>}
        </div>
        <div className="lpopup-search">
          <Icon name="search" />
          <input {...PLAIN_INPUT} data-autofocus role="combobox" aria-expanded aria-controls={id} aria-autocomplete="list" aria-activedescendant={shown[active] ? `${id}-${active}` : undefined} aria-label={hint[mode]} placeholder={hint[mode]} value={query} onChange={(e) => ((entered.current = false), setQuery(e.currentTarget.value))} />
        </div>
        <PopupList id={id} items={shown} active={active} maxRows={16} empty={empty} onActive={setActive} onPick={pick} />
      </div>
    </Popup>
  );
}

let close: (() => void) | null = null;

function show(props: { mode: QuickMode; pick?: string; onBrowse?: () => void }, done: (v?: Value) => void) {
  close?.();
  const actions = props.pick ? [] : actionItems();
  let open = true;
  const finish = (v?: Value) => {
    if (!open) return;
    open = false;
    close = null;
    // 同步卸载，焦点先还回原处，再执行选中的操作。
    flushSync(shut);
    done(v);
  };
  const shut = openOverlay(() => <QuickOpen {...props} actions={actions} onClose={finish} />);
  close = () => finish();
}

export const quickOpen = (mode: QuickMode) => show({ mode }, (v) => v && go(v));

/** 挑选一个文件；也可以浏览项目外的。取消返回 null。 */
export function pickProjectFile(title: string): Promise<FileId | null> {
  return new Promise((resolve) => {
    let browsing = false;
    show(
      {
        mode: 'files', pick: title,
        onBrowse: () => {
          browsing = true;
          close?.();
          void pickFile({ title }).then((p) => {
            const at = p ? Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\')) : -1;
            resolve(p ? { root: p.slice(0, at) || '/', path: p.slice(at + 1) } : null);
          });
        },
      },
      (v) => browsing || resolve(v && 'file' in v ? v.file : null),
    );
  });
}
