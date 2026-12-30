/** “查找”工具窗口：在项目文件里搜索与替换。 */
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent } from 'react';
import { EditorView } from '@codemirror/view';
import { pressed } from '@/actions/listKeys';
import { shortcutText } from '@/actions/registry';
import { rpc } from '@/api/client';
import type { FileId, SearchMatch, SearchResult } from '@/api/contract';
import { useTabActive } from '@/app/toolWindowContext';
import { tr } from '@/i18n';
import { services } from '@/services';
import { fileKey } from '@/state/changes';
import { useUiState } from '@/state/settings';
import { Button, Checkbox, EmptyState, IconButton, SearchField, Splitter, TextField, fileIcon, openMenuAt } from '@/ui';
import type { MenuEntry } from '@/ui';
import { CodeEditor } from '@/ui/editor';
import type { CodeEditorHandle } from '@/ui/editor';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TextFragment, TreeHandle, TreeNodeLike } from '@/ui/tree';
import { closeUsages, exclude, matchKey, remaining, replace, runSearch, setQuery, useSearch } from './store';
import './search.css';

interface Node extends TreeNodeLike<Node> {
  file: FileId;
  match?: SearchMatch;
  matches: SearchMatch[];
}

const dirOf = (p: string) => p.split('/').slice(0, -1).join('/');
const nameOf = (p: string) => p.split('/').pop()!;

/** 正在输入时稍等一下再搜。 */
const DELAY = 250;

/** 停在侧边时放不下左右两栏：条件分两行写，预览移到结果下面。 */
const NARROW = 560;
function useNarrow() {
  const ref = useRef<HTMLDivElement>(null);
  const [narrow, setNarrow] = useState(false);
  useLayoutEffect(() => {
    if (typeof ResizeObserver === 'undefined') return;
    // 收起来时宽度是 0，不能当成变窄。
    const ro = new ResizeObserver(([e]) => e.contentRect.width > 0 && setNarrow(e.contentRect.width < NARROW));
    ro.observe(ref.current!);
    return () => ro.disconnect();
  }, []);
  return [ref, narrow] as const;
}

export function SearchView() {
  const { query, replacing: replaceOn, replacement, result: found, busy, error, excluded, focus, usages } = useSearch();
  const result = usages?.result ?? found;
  const replacing = replaceOn && !usages;
  const active = useTabActive();
  const input = useRef<HTMLInputElement>(null);
  const [masks, setMask] = useUiState('search.mask', '');
  const [state] = useState(() => new TreeState());
  const tree = useRef<TreeHandle<Node>>(null);
  const [current, setCurrent] = useState<Node | null>(null);
  const [box, narrow] = useNarrow();

  // 激活窗口时焦点落在输入框，而不是结果树。
  useEffect(() => input.current?.setAttribute('data-tool-window-focus', 'true'), []);
  useEffect(() => {
    if (!active || !focus) return;
    input.current?.focus();
    input.current?.select();
  }, [focus, active]);
  // 过滤条件记在设置里，下次打开仍然有效。
  useEffect(() => {
    if ((query.mask ?? '') !== masks) setQuery({ mask: masks });
  }, [masks]);
  const signature = JSON.stringify([query, replacing && replacement, replacing]);
  const last = useRef(found ? signature : '');
  useEffect(() => {
    if (last.current === signature) return;
    const t = setTimeout(() => {
      last.current = signature;
      void runSearch();
    }, DELAY);
    return () => clearTimeout(t);
  }, [signature]);

  const files = useMemo(() => (result ? remaining(result, excluded) : []), [result, excluded]);
  const roots = useMemo<Node[]>(() => files.map(({ file, matches }) => ({ id: fileKey(file), file, matches, children: matches.map((m) => ({ id: matchKey(file, m), file, match: m, matches: [m] })) })), [files]);
  const total = files.reduce((a, f) => a + f.matches.length, 0);
  // 换了结果时预览跟到第一处。
  useEffect(() => setCurrent(roots[0]?.children?.[0] ?? null), [result]);

  const open = (n: Node, focusEditor = true) => {
    const m = n.match ?? n.matches[0];
    services.openFile({ ref: { kind: 'worktree', ...n.file }, line: m.line });
    if (!focusEditor) input.current?.focus();
  };
  const groups = (nodes: readonly Node[]): SearchResult['files'] => {
    const by = new Map<string, { file: FileId; matches: SearchMatch[] }>();
    for (const n of nodes) {
      const g = by.get(fileKey(n.file)) ?? { file: n.file, matches: [] };
      g.matches = [...new Set([...g.matches, ...n.matches])].sort((a, b) => a.line - b.line || a.column - b.column);
      by.set(fileKey(n.file), g);
    }
    return [...by.values()];
  };
  const drop = (nodes: readonly Node[]) => exclude(groups(nodes).flatMap((g) => g.matches.map((match) => ({ file: g.file, match }))));

  const view = useCallback(
    (n: Node): NodeView => {
      const actions = [
        ...(replacing ? [{ id: 'replace', title: tr('Replace', '替换'), icon: 'replace', onClick: () => void replace([{ file: n.file, matches: n.matches }], false) }] : []),
        { id: 'exclude', title: tr('Remove From Results', '从结果中移除'), icon: 'closeSmall', onClick: () => drop([n]) },
      ];
      if (!n.match) return { icon: fileIcon(n.file.path), text: [{ text: nameOf(n.file.path), main: true }, { text: `  ${dirOf(n.file.path)}`, gray: true }, { text: `  ${n.matches.length}`, gray: true }], actions, tooltip: n.file.path };
      const { text, at, length, replacement: r } = n.match;
      const parts: TextFragment[] = [{ text: text.slice(0, at), main: true }, { text: text.slice(at, at + length), className: r === undefined ? 'srch-hit' : 'srch-old' }];
      if (r) parts.push({ text: r.replace(/\n/g, '⏎'), className: 'srch-new' });
      parts.push({ text: text.slice(at + length) });
      return { text: parts, right: <span className="srch-line">{n.match.line + 1}</span>, actions };
    },
    [replacing],
  );
  const menu = (nodes: Node[]): MenuEntry[] => [
    { text: tr('Open', '打开'), icon: 'edit', shortcut: shortcutText('list.open'), run: () => nodes.forEach((n) => open(n)) },
    replacing && { text: tr('Replace', '替换'), icon: 'replace', run: () => replace(groups(nodes), nodes.length > 1) },
    { text: tr('Remove From Results', '从结果中移除'), shortcut: shortcutText('list.delete'), run: () => drop(nodes) },
    '-',
    { text: tr('Copy Path', '复制路径'), icon: 'copy', run: () => services.copyToClipboard(groups(nodes).map((g) => g.file.path).join('\n')) },
    { text: tr('Copy Line', '复制所在行'), disabled: !nodes.some((n) => n.match), run: () => services.copyToClipboard(nodes.flatMap((n) => n.match ?? []).map((m) => m.text).join('\n')) },
  ];
  const keys = (e: KeyboardEvent) => {
    if (e.key !== 'ArrowDown' || e.altKey) return;
    e.preventDefault();
    const first = tree.current?.rows().find((r) => r.node.match) ?? tree.current?.rows()[0];
    if (first) tree.current!.selectNode(first.node.id, { focus: true });
  };
  const now = () => {
    last.current = signature;
    void runSearch();
  };
  const stale = busy && !!result;
  const word = usages || (query.text && !busy && !error);

  return (
    <div className="srch" ref={box} data-narrow={narrow || undefined}>
      {usages && (
        <div className="srch-usages">
          <b className="ellipsis">{tr(`Usages of “${usages.name}”`, `“${usages.name}”的用法`)}</b>
          <Button variant="link" onClick={closeUsages}>{tr('Back to Find', '返回查找')}</Button>
        </div>
      )}
      <div className="srch-form" hidden={!!usages}>
        <IconButton icon={replacing ? 'chevronDown' : 'chevronRight'} text={replacing ? tr('Hide Replace', '收起替换') : tr('Show Replace', '展开替换')} onClick={() => useSearch.setState({ replacing: !replacing })} />
        <div className="srch-fields">
          <SearchField
            ref={input}
            value={query.text}
            onChange={(text) => setQuery({ text })}
            options={{ matchCase: !!query.caseSensitive, words: !!query.words, regex: !!query.regex }}
            onOptionsChange={(o) => setQuery({ caseSensitive: o.matchCase, words: o.words, regex: o.regex })}
            historyKey="search.text"
            onEnter={now}
            onKeyDown={keys}
            error={error ?? undefined}
            width="100%"
            placeholder={tr('Text to find in the project', '在项目文件中查找')}
            aria-label={tr('Find', '查找')}
          />
          {replacing && (
            <TextField
              value={replacement}
              onChange={(v) => useSearch.setState({ replacement: v })}
              width="100%"
              mono
              placeholder={query.regex ? tr('Replace with ($1 for groups)', '替换为（$1 表示分组）') : tr('Replace with', '替换为')}
              aria-label={tr('Replace with', '替换为')}
              onKeyDown={(e) => e.key === 'Enter' && now()}
            />
          )}
        </div>
        <TextField value={masks} onChange={setMask} width={narrow ? '100%' : 170} mono placeholder="*.java, !*Test.*" aria-label={tr('File mask', '文件名过滤')} onKeyDown={(e) => e.key === 'Enter' && now()} />
        <Checkbox checked={!!query.ignored} onChange={(ignored) => setQuery({ ignored })}>{tr('Ignored files', '包括忽略的文件')}</Checkbox>
        {replacing && <Button disabled={!total || busy} onClick={() => void replace(files, true)}>{tr('Replace All', '全部替换')}</Button>}
      </div>
      <div className="srch-info secondary">
        {query.dir && !usages && (
          <span className="srch-dir">
            {tr('In', '范围：')} {query.dir.path || tr('project root', '项目根目录')}
            <IconButton size="inline" icon="closeSmall" text={tr('Search the Whole Project', '搜索整个项目')} onClick={() => setQuery({ dir: undefined })} />
          </span>
        )}
        {busy && !result ? tr('Searching…', '正在搜索…') : result && !error ? (result.truncated ? tr(`First ${total} matches in ${files.length} files`, `前 ${total} 处，${files.length} 个文件`) : tr(`${total} matches in ${files.length} files`, `${total} 处，${files.length} 个文件`)) : null}
      </div>
      <Splitter
        direction={narrow ? 'vertical' : 'horizontal'} storageKey={narrow ? 'search.splitNarrow' : 'search.split'} defaultSize={narrow ? 0.6 : 0.5} minFirst={narrow ? 120 : 200} minSecond={narrow ? 100 : 160} divider="line" className={stale ? 'srch-stale' : undefined}
        first={
          <Tree<Node>
            roots={roots}
            state={state}
            view={view}
            defaultExpanded
            multi
            searchText={false}
            ariaLabel={tr('Search Results', '查找结果')}
            dataAttrs={{ 'data-context': 'searchTree' }}
            onSelectionChange={(l) => setCurrent(l[l.length - 1] ?? null)}
            onActivate={(n) => (n.match ? (open(n), true) : false)}
            onKeyDown={(e, nodes) => {
              if (pressed(e, 'list.open')) nodes.forEach((n) => open(n));
              else if (pressed(e, 'list.delete')) drop(nodes);
              else return;
              e.preventDefault();
            }}
            onContextMenu={({ x, y, node }) => {
              if (!node) return;
              const picked = tree.current!.rows().map((r) => r.node).filter((n) => state.selected.has(n.id));
              openMenuAt({ left: x, right: x, top: y, bottom: y }, () => menu(picked.includes(node) ? picked : [node]));
            }}
            empty={word && result ? tr('Nothing found', '没有找到') : ''}
            handleRef={tree}
          />
        }
        second={current ? <Preview file={current.file} match={current.match ?? current.matches[0]} version={result} /> : <EmptyState style={{ height: '100%' }} lines={[]} />}
      />
    </div>
  );
}

/** 选中结果所在文件的只读预览。 */
export function Preview({ file, match, version }: { file: FileId; match: Pick<SearchMatch, 'line' | 'column' | 'length'>; version?: unknown }) {
  const [doc, setDoc] = useState<{ key: string; text: string } | null>(null);
  const [handle, setHandle] = useState<CodeEditorHandle | null>(null);
  const key = fileKey(file);
  useEffect(() => {
    let live = true;
    rpc('content.load', { ref: { kind: 'worktree', ...file } }).then((c) => live && setDoc({ key, text: c.text }), () => live && setDoc(null));
    return () => {
      live = false;
    };
  }, [key, version]);
  const ready = doc?.key === key;
  useEffect(() => {
    if (!handle || !ready) return;
    const f = requestAnimationFrame(() => {
      const { view } = handle;
      if (match.line >= view.state.doc.lines) return;
      const l = view.state.doc.line(match.line + 1);
      const from = Math.min(l.from + match.column, l.to);
      view.dispatch({ selection: { anchor: from, head: Math.min(from + match.length, l.to) }, effects: EditorView.scrollIntoView(from, { y: 'center' }) });
    });
    return () => cancelAnimationFrame(f);
  }, [handle, ready, doc, match.line, match.column, match.length]);
  return (
    <div className="srch-preview">
      <div className="srch-path secondary ellipsis">{file.path}</div>
      {doc && <CodeEditor value={doc.text} docKey={doc.key} fileName={file.path} readOnly onReady={setHandle} ariaLabel={tr('Preview', '预览')} />}
    </div>
  );
}
