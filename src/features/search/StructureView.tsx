/** “结构”工具窗口：当前文件里的类、方法、标题，随光标移动高亮所在的一项。 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { rpc } from '@/api/client';
import type { CodeSymbol, FileId } from '@/api/contract';
import { FileTab } from '@/features/history/FileTab';
import { openDocument } from '@/features/history/fileDocument';
import { openFiles } from '@/features/history/target';
import { tr } from '@/i18n';
import { useLayout } from '@/state/layout';
import { choose } from '@/ui';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TreeHandle, TreeNodeLike } from '@/ui/tree';
import { here, jump } from './nav';
import { SymbolIcon, kindName } from './symbolIcon';

export interface OutlineNode extends TreeNodeLike<OutlineNode> {
  symbol: CodeSymbol;
}

/** 按层数还原成树。跳级的（如 # 之后直接 ###）挂在最近的上级下面。 */
export function outlineTree(list: readonly CodeSymbol[]): OutlineNode[] {
  const roots: OutlineNode[] = [];
  const path: OutlineNode[] = [];
  const seen = new Map<string, number>();
  for (const symbol of list) {
    while (path.length && path[path.length - 1].symbol.depth >= symbol.depth) path.pop();
    const parent = path[path.length - 1];
    // 编号不含行号：在上面插入几行后，展开与选中状态不变。
    const key = `${parent?.id ?? ''}/${symbol.kind}:${symbol.name}`;
    const n = seen.get(key) ?? 0;
    seen.set(key, n + 1);
    const node: OutlineNode = { id: n ? `${key}#${n}` : key, symbol };
    if (parent) (parent.children as OutlineNode[] | undefined)?.push(node) ?? (parent.children = [node]);
    else roots.push(node);
    path.push(node);
  }
  return roots;
}

/** 光标所在的那一项：最后一个不晚于该行的。 */
export const symbolAt = (list: readonly CodeSymbol[], line: number) => list.reduce((found, s, i) => (s.line <= line ? i : found), -1);

/** 当前标签里的工作区文件。 */
function useActiveFile(): FileId | null {
  const id = useLayout((s) => s.activeEditor);
  const tab = useLayout((s) => s.editors.find((e) => e.id === id));
  return tab?.component === FileTab && !tab.props.rev ? (tab.props.file as FileId) : null;
}

export function StructureView() {
  const file = useActiveFile();
  return file ? <Outline key={`${file.root}\u0000${file.path}`} file={file} /> : <div className="structure-empty secondary">{tr('Open a file to see its structure', '打开文件后显示它的结构')}</div>;
}

function Outline({ file }: { file: FileId }) {
  const doc = useMemo(() => openDocument(file), []);
  const text = doc.use((s) => s.text);
  const [list, setList] = useState<CodeSymbol[] | null>(null);
  const [state] = useState(() => new TreeState());
  const tree = useRef<TreeHandle<OutlineNode>>(null);
  useEffect(() => {
    let live = true;
    const t = setTimeout(() => rpc('search.outline', { path: file.path, text }).then((r) => live && setList((old) => (JSON.stringify(old) === JSON.stringify(r) ? old : r)), () => {}), list ? 400 : 0);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [text]);
  const roots = useMemo(() => outlineTree(list ?? []), [list]);
  const flat = useMemo(() => {
    const out: OutlineNode[] = [];
    const walk = (l: readonly OutlineNode[]) => l.forEach((n) => (out.push(n), walk(n.children ?? [])));
    walk(roots);
    return out;
  }, [roots]);
  // 光标位置没有事件可订阅，低频查看即可；用户正在操作这棵树时不去打扰。
  useEffect(() => {
    let last = -1;
    const t = setInterval(() => {
      const line = openFiles.get(useLayout.getState().activeEditor ?? '')?.handle?.cursorLine();
      if (line === undefined || line === last) return;
      last = line;
      const n = flat[symbolAt(flat.map((x) => x.symbol), line)];
      if (n && !document.activeElement?.closest('[data-tool-window="structure"]')) tree.current?.selectNode(n.id, { focus: false });
    }, 300);
    return () => clearInterval(t);
  }, [flat]);
  const view = useCallback(
    ({ symbol: s }: OutlineNode): NodeView => ({ icon: <span className="structure-icon"><SymbolIcon kind={s.kind} /></span>, text: [{ text: s.name, main: true }], tooltip: `${kindName(s.kind)} ${s.name}`, right: <span className="srch-line">{s.line + 1}</span> }),
    [],
  );
  return (
    <Tree<OutlineNode>
      roots={roots}
      state={state}
      view={view}
      defaultExpanded
      activateBranches
      multi={false}
      ariaLabel={tr('Structure', '结构')}
      dataAttrs={{ 'data-tool-window-focus': true, 'data-context': 'structure' }}
      onActivate={({ symbol: s }) => (jump(file, s.line, s.column), true)}
      empty={list ? tr('Nothing to show for this file', '这个文件没有可列出的结构') : ''}
      handleRef={tree}
    />
  );
}

/** Ctrl+F12：弹出当前文件的结构，输入即过滤。 */
export async function structurePopup() {
  const place = here();
  if (!place) return;
  const list = await rpc('search.outline', { path: place.file.path, text: openDocument(place.file).state.text });
  const i = await choose<number>({
    title: tr('File Structure', '文件结构'),
    items: list.map((s, value) => ({ value, text: s.name, iconNode: <SymbolIcon kind={s.kind} />, secondary: s.container, trailing: String(s.line + 1) })),
    selected: Math.max(0, symbolAt(list, place.line)),
    searchField: true,
    minWidth: 420,
    maxRows: 18,
    emptyText: tr('Nothing to show for this file', '这个文件没有可列出的结构'),
  });
  if (i !== undefined) jump(place.file, list[i].line, list[i].column);
}
