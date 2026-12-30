/** 文件工具窗口：项目文件树，以及 “Show Repository at Revision” 打开的只读树。 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { create } from 'zustand';
import { eventShortcut, shortcutText } from '@/actions/registry';
import { on, rpc } from '@/api/client';
import type { FileId, FileStatus, Hash, Root } from '@/api/contract';
import { currentFile } from '@/app/actions/git';
import { fileMenuParts } from '@/app/fileHooks';
import { joinPath } from '@/app/paths';
import { ToolWindowActions } from '@/app/toolWindowContext';
import { hasService } from '@/app/serviceUtil';
import { without } from '@/host';
import { tr } from '@/i18n';
import { isMac, isWindows } from '@/platform';
import { services } from '@/services';
import { fileKey, useChanges } from '@/state/changes';
import { activateToolWindow, useLayout } from '@/state/layout';
import { notifyError } from '@/state/notifications';
import { getRepo, keepStore, plainRoot, useProject } from '@/state/project';
import { useUiState } from '@/state/settings';
import { settled } from '@/state/settled';
import { Icon, IconButton, Spinner, Tabs, fileIcon, openMenuAt } from '@/ui';
import type { MenuEntry } from '@/ui';
import { statusColor } from '@/ui/changes';
import { Tree, TreeState } from '@/ui/tree';
import type { DragPayload, NodeView, TreeHandle } from '@/ui/tree';
import { comparePair, gitSubmenu, twoFiles } from './fileMenu';
import { openDirectoryCompare } from './compare';
import { javaPackage } from './fileNames';
import { canMove, copyItems, deleteItems, moveTo, newFile, newJava, onCreated, parentOf, paste, renameItem, useFileClipboard } from './fileOps';
import { buildTree, FileTreeSource, isDirectory, nodeId } from './fileTree';
import type { FileNode } from './fileTree';
import { shortHash } from './format';
import { revText } from './open';
import { againstLocal, requestOf } from './requests';
import { useTreeTarget } from './target';
import type { FileTarget } from './target';
import './history.css';

interface RevisionTree {
  id: string;
  root: Root;
  hash: Hash;
  title: string;
  source: FileTreeSource;
  state: TreeState;
}

const useTrees = create<{ trees: RevisionTree[]; active: string }>(() => ({ trees: [], active: 'project' }));
useProject.subscribe((s, prev) => s.project?.id !== prev.project?.id && useTrees.setState({ trees: [], active: 'project' }));
keepStore(useTrees);

export async function browseRevision(root: Root, rev: string) {
  let hash: Hash | null = null;
  try {
    hash = await rpc('repo.resolve', { root, rev });
  } catch (e) {
    notifyError(tr('Show Repository at Revision', '显示修订处的仓库'), e);
    return;
  }
  if (!hash) {
    notifyError(tr('Show Repository at Revision', '显示修订处的仓库'), new Error(tr(`Unknown revision ${rev}`, `未知的修订 ${rev}`)));
    return;
  }
  const id = `${root}@${hash}`;
  const { trees } = useTrees.getState();
  if (!trees.some((t) => t.id === id)) {
    const title = tr(`${getRepo(root)?.name} at ${shortHash(hash)}`, `${getRepo(root)?.name} @ ${shortHash(hash)}`);
    trees.push({ id, root, hash, title, source: new FileTreeSource(hash), state: new TreeState({ expanded: [nodeId(root, '')] }) });
  }
  useTrees.setState({ trees: [...trees], active: id });
  activateToolWindow('files');
}

const project = { source: new FileTreeSource(null), state: new TreeState() };

/** 留意用户有没有新的点击或按键。 */
function untilInput(then?: () => void) {
  let over = false;
  const stop = () => ['pointerdown', 'keydown'].forEach((t) => window.removeEventListener(t, note, true));
  const note = () => {
    over = true;
    stop();
    then?.();
  };
  ['pointerdown', 'keydown'].forEach((t) => window.addEventListener(t, note, true));
  return { over: () => over, stop };
}

let revealFile: ((f: FileId, focus: boolean) => Promise<void>) | null = null;

/** 供快捷键调用；窗口可能刚刚打开，等它挂载。 */
export async function selectOpenedFile(f: FileId) {
  useTrees.setState({ active: 'project' });
  if (!revealFile) await new Promise((r) => setTimeout(r, 50));
  await revealFile?.(f, true);
}

function closeTree(id: string) {
  useTrees.setState((s) => ({ trees: s.trees.filter((t) => t.id !== id), active: s.active === id ? 'project' : s.active }));
}

export function FilesView() {
  const { trees, active } = useTrees();
  const projectId = useProject((s) => s.project?.id);
  useEffect(() => () => useTreeTarget.setState({ target: null }), []);
  // 换项目后旧仓库的内容全部作废。
  const last = useRef(projectId);
  if (last.current !== projectId) {
    last.current = projectId;
    project.source.use.setState({ dirs: new Map() });
    project.state = new TreeState();
    queueMicrotask(() => useTrees.setState({ trees: [], active: 'project' }));
  }
  return (
    <div className="files-view">
      {trees.length > 0 && (
        <Tabs
          variant="tool"
          tabs={[{ id: 'project', title: tr('Project', '项目'), closable: false }, ...trees.map((t) => ({ id: t.id, title: t.title, closable: true }))]}
          active={active}
          onSelect={(id) => useTrees.setState({ active: id })}
          onClose={closeTree}
          label={tr('Repositories', '仓库')}
        />
      )}
      <div className="files-tree" hidden={active !== 'project'} data-files-tree>
        <ProjectTree key={projectId} active={active === 'project'} />
      </div>
      {trees.map((t) => (
        <div key={t.id} className="files-tree" hidden={active !== t.id}>
          <RevisionTreeView tree={t} active={active === t.id} />
        </div>
      ))}
    </div>
  );
}

/** 展开目录时载入内容。 */
function useLazyLoad(source: FileTreeSource, state: TreeState, roots: readonly FileNode[]) {
  useEffect(() => {
    const check = () => {
      const above: string[] = [];
      const walk = (nodes: readonly FileNode[]) => {
        for (const n of nodes) {
          if (!isDirectory(n) || !state.isExpanded(n, false)) continue;
          // 并在一行里的各层算是一起展开的：以后分成几行时，里面的内容还在眼前。
          above.push(...(n.aliases?.filter((id) => !state.isExpanded({ id }, false)) ?? []));
          if (!source.has(n.id)) void source.load(n.root, n.path);
          else walk(n.children ?? []);
        }
      };
      walk(roots);
      if (above.length) state.setExpanded(above, true);
    };
    check();
    return state.subscribe(check);
  }, [source, state, roots]);
}

/** 链接是叠在文件图标上的角标。 */
const SymlinkIcon = ({ name }: { name: string }) => (
  <span className="files-symlink">
    <Icon name={fileIcon(name)} />
    <Icon name="symlink" />
  </span>
);

const view = (n: FileNode, color?: string, right?: string): NodeView => {
  if (n.kind === 'loading') return { icon: <Spinner size={16} />, text: [{ text: tr('Loading…', '正在加载…'), gray: true }] };
  if (n.kind === 'error') return { icon: 'statusError', text: [{ text: n.name, color: 'var(--fg-error)' }] };
  const icon = n.kind === 'root' ? 'folder' : n.kind === 'directory' ? 'folder' : n.kind === 'submodule' ? 'submodule' : n.kind === 'symlink' ? <SymlinkIcon name={n.name} /> : fileIcon(n.name);
  return { icon, text: [{ text: n.name, main: true, bold: n.kind === 'root', color }, ...(right ? [{ text: `\u00a0\u00a0${right}`, gray: true }] : [])] };
};

const absolutePath = (n: FileNode) => (n.path ? joinPath(n.root, isWindows ? n.path.replace(/\//g, '\\') : n.path) : n.root);
const fileOf = (n: FileNode): FileId => ({ root: n.root, path: n.path });
const real = (n: FileNode) => n.kind !== 'loading' && n.kind !== 'error';
const itemOf = (n: FileNode) => ({ ...fileOf(n), isDirectory: isDirectory(n) });
/** 新建、粘贴的去处：目录本身，或文件所在的目录。 */
const directoryOf = (n: FileNode): FileId => (isDirectory(n) ? fileOf(n) : { root: n.root, path: parentOf(n.path) });
const canOpen = (n: FileNode) => n.kind === 'file' || n.kind === 'symlink';

function toTarget(nodes: readonly FileNode[]): FileTarget | null {
  const list = nodes.filter(real);
  if (!list.length) return null;
  return { files: list.map((n) => ({ ...fileOf(n), isDirectory: isDirectory(n) })), directory: list.some(isDirectory) };
}

function ProjectTree({ active }: { active: boolean }) {
  const repos = useProject((s) => s.repos);
  const snapshot = useChanges((s) => s.snapshot);
  const [showIgnored, setShowIgnored] = useUiState('files.showIgnored', true);
  const [compact, setCompact] = useUiState('files.compactFolders', true);
  const plain = useProject((s) => plainRoot(s.project));
  const projectName = useProject((s) => s.project?.name ?? '');
  const [follow, setFollow] = useUiState('files.alwaysSelectOpenedFile', true);
  const { source, state } = project;
  const dirs = source.use((s) => s.dirs);
  const tree = useRef<TreeHandle<FileNode>>(null);
  const names = [plain ?? '', ...repos.map((r) => `${r.root}\u0000${r.name}`)].join('\n');
  const roots = useMemo(() => {
    const list = [...(plain ? [{ root: plain, name: projectName }] : []), ...repos];
    // 项目目录里只有仓库、没有别的文件时，不必多一个空节点。
    return buildTree(list, dirs, showIgnored, compact).filter((n) => n.root !== plain || !repos.length || n.children!.some(real));
  }, [names, dirs, showIgnored, compact]);
  useEffect(() => {
    if (plain) void source.load(plain, '');
  }, [plain]);
  const only = roots.length === 1 ? roots[0].root : null;
  useLazyLoad(source, state, roots);

  // 只有一个根时直接展开。
  useEffect(() => {
    if (only && !state.toJSON().collapsed?.includes(nodeId(only, ''))) state.setExpanded([nodeId(only, '')], true);
  }, [only]);

  const refresh = useCallback(() => {
    const s = useProject.getState();
    if (!s.project) return;
    const all = [plainRoot(s.project), ...s.repos.map((r) => r.root)].filter((r) => r !== null);
    void source.refresh(new Set(all), (id) => state.isExpanded({ id }, false) || id === nodeId(all[0], ''));
  }, []);
  // 文件集合可能变化时才重新读取目录；单纯的内容修改不必。
  const signature = useMemo(() => {
    const changed = snapshot?.changelists.flatMap((l) => l.changes.filter((c) => c.status !== 'modified').map((c) => `${c.status}${fileKey(c)}`)) ?? [];
    return [...repos.map((r) => r.head), ...changed, ...(snapshot?.unversioned.map(fileKey) ?? [])].join('\n');
  }, [snapshot, repos]);
  const lastSignature = useRef(signature);
  useEffect(() => {
    if (lastSignature.current === signature) return;
    lastSignature.current = signature;
    const t = setTimeout(refresh, 200);
    return () => clearTimeout(t);
  }, [signature]);
  // 空目录、被忽略的文件不出现在 git 的状态里，靠文件变化事件发现。
  useEffect(() => {
    const later = settled(refresh, 400);
    const mine = (e: { project: string }) => e.project === useProject.getState().project?.id;
    const off = [on('repo.changed', (e) => mine(e) && e.kinds.includes('worktree') && later()), on('files.changed', (e) => mine(e) && later())];
    window.addEventListener('focus', later);
    return () => {
      later.cancel();
      off.forEach((f) => f());
      window.removeEventListener('focus', later);
    };
  }, []);

  const statuses = useMemo(() => {
    const m = new Map<string, FileStatus>();
    for (const l of snapshot?.changelists ?? []) for (const c of l.changes) m.set(fileKey(c), c.status);
    for (const f of snapshot?.conflicts ?? []) m.set(fileKey(f), 'conflict');
    for (const f of snapshot?.unversioned ?? []) m.set(fileKey(f), 'unversioned');
    return m;
  }, [snapshot]);
  const nodeView = useCallback(
    (n: FileNode) => {
      const s = n.ignored ? 'ignored' : statuses.get(n.id);
      return view(n, s && statusColor(s), n.kind === 'root' ? (repos.find((r) => r.root === n.root)?.branch ?? undefined) : undefined);
    },
    [statuses, repos],
  );

  const [wanted, setWanted] = useState<{ id: string; focus: boolean } | null>(null);
  const reveal = useCallback(async (f: FileId, focus = false, ready?: Promise<unknown>) => {
    // 等目录读完的工夫，用户可能已经点了别处或开始输入，这时不能再把选中和焦点抢回来。
    const input = untilInput();
    try {
      await ready;
      if (!input.over()) await source.reveal(f, state);
      if (!input.over()) setWanted({ id: fileKey(f), focus });
    } finally {
      input.stop();
    }
  }, []);
  // 展开后的行在渲染之后才存在。
  useEffect(() => {
    if (!wanted) return;
    // 要找的目录可能并在别的一行里。
    const id = tree.current?.rows().find((r) => r.node.aliases?.includes(wanted.id))?.node.id ?? wanted.id;
    if (tree.current?.selectNode(id, { focus: wanted.focus })) return setWanted(null);
    return untilInput(() => setWanted(null)).stop;
  }, [wanted, roots]);
  useEffect(() => {
    revealFile = reveal;
    // 新建、改名之后磁盘通知还没到，先把所在目录重读一遍。
    onCreated((f) => void reveal(f, true, source.load(f.root, parentOf(f.path), true)));
    return () => {
      revealFile = null;
      onCreated(() => {});
    };
  }, []);
  const clipboard = useFileClipboard();
  const activeEditor = useLayout((s) => s.activeEditor);
  useEffect(() => {
    if (!follow || !active) return;
    const f = currentFile();
    if (f && !state.selected.has(fileKey(f))) void reveal(f);
  }, [activeEditor, follow, active]);

  const open = (n: FileNode) => services.openFile({ ref: { kind: 'worktree', ...fileOf(n) } });
  const newMenu = (n: FileNode): MenuEntry => {
    const dir = directoryOf(n);
    const java = javaPackage(dir.path) !== null && (['class', 'interface', 'enum', 'record'] as const).map((k) => ({ text: { class: tr('Java Class', 'Java 类'), interface: tr('Java Interface', 'Java 接口'), enum: tr('Java Enum', 'Java 枚举'), record: 'Java Record' }[k], icon: fileIcon('A.java'), run: () => newJava(dir, k) }));
    return {
      text: tr('New', '新建'), icon: 'add',
      submenu: [{ text: tr('File', '文件'), icon: fileIcon('a.txt'), shortcut: isMac ? '⌘N' : 'Alt+Insert', run: () => newFile(dir, false) }, { text: tr('Directory', '目录'), icon: 'folder', run: () => newFile(dir, true) }, ...(java ? ['-' as const, ...java] : [])],
    };
  };
  const menu = (nodes: FileNode[]): MenuEntry[] => {
    const target = toTarget(nodes);
    if (!target) return [];
    const [n] = nodes;
    const abs = absolutePath(n);
    const single = nodes.length === 1;
    const pair = twoFiles(target);
    const paths = (abs: boolean) => nodes.filter(real).map((x) => (abs ? absolutePath(x) : x.path)).join('\n');
    const guard = (p: Promise<unknown>) => void p.catch((e) => notifyError(tr('Operation Failed', '操作失败'), e));
    const items = nodes.filter((x) => real(x) && x.path).map(itemOf);
    return [
      single && newMenu(n),
      single && '-',
      ...fileMenuParts(nodes.filter(real).map(itemOf), 'tree'),
      { text: tr('Open', '打开'), icon: 'edit', shortcut: 'F4', disabled: !nodes.some(canOpen), run: () => nodes.filter(canOpen).forEach(open) },
      !without('desktop') && { text: tr('Open in External Editor', '在外部编辑器中打开'), disabled: !single || !canOpen(n), run: () => services.editSource(fileOf(n)) },
      '-',
      { text: tr('Cut', '剪切'), icon: 'cut', shortcut: isMac ? '⌘X' : 'Ctrl+X', disabled: !items.length, run: () => copyItems(items, true) },
      { text: tr('Copy', '复制'), icon: 'copy', shortcut: isMac ? '⌘C' : 'Ctrl+C', disabled: !items.length, run: () => copyItems(items, false) },
      { text: tr('Paste', '粘贴'), icon: 'paste', shortcut: isMac ? '⌘V' : 'Ctrl+V', disabled: !single || !clipboard.items.length, run: () => paste(directoryOf(n)) },
      { text: tr('Rename…', '重命名…'), shortcut: 'F2', disabled: items.length !== 1, run: () => renameItem(items[0]) },
      { text: tr('Delete…', '删除…'), icon: 'delete', shortcut: isMac ? '⌫' : 'Delete', disabled: !items.length, run: () => deleteItems(items) },
      '-',
      !without('desktop') && { text: isMac ? tr('Reveal in Finder', '在访达中显示') : tr('Show in Explorer', '在资源管理器中显示'), disabled: !single, run: () => guard(rpc('app.revealInFileManager', { path: abs })) },
      hasService('openTerminal') && { text: tr('Open in Terminal', '在终端中打开'), icon: 'terminal', disabled: !single, run: () => services.openTerminal(isDirectory(n) ? abs : joinPath(n.root, parentOf(n.path))) },
      !without('desktop') && { text: tr('Open in System Terminal', '在系统终端中打开'), disabled: !single || !isDirectory(n), run: () => guard(rpc('app.openTerminal', { path: abs })) },
      '-',
      { text: tr('Copy Absolute Path', '复制绝对路径'), run: () => guard(services.copyToClipboard(paths(true))) },
      { text: tr('Copy Relative Path', '复制相对路径'), disabled: nodes.some((x) => !x.path), run: () => guard(services.copyToClipboard(paths(false))) },
      '-',
      pair && { text: tr('Compare Files', '比较文件'), icon: 'diff', shortcut: shortcutText('files.compareFiles'), run: () => guard(comparePair(pair)) },
      nodes.every((x) => getRepo(x.root)) && gitSubmenu(target),
    ];
  };
  const locate = () => {
    const f = currentFile();
    if (f) void reveal(f, true);
  };

  return (
    <>
      {active && (
        <ToolWindowActions>
          <IconButton icon="locate" text={tr('Select Opened File', '选择打开的文件')} shortcut={shortcutText('files.selectOpened')} disabled={!activeEditor} onClick={locate} />
          <IconButton icon="collapseAll" text={tr('Collapse All', '全部折叠')} onClick={() => tree.current?.collapseAll(roots.length === 1)} />
          <IconButton
            icon="viewOptions"
            text={tr('View Options', '视图选项')}
            onClick={(e) =>
              openMenuAt(e.currentTarget, () => [
                { text: tr('Always Select Opened File', '始终选择打开的文件'), checked: follow, run: () => setFollow(!follow) },
                { text: tr('Compact Middle Folders', '合并只有一层的目录'), checked: compact, run: () => setCompact(!compact) },
                { text: tr('Show Ignored Files', '显示忽略的文件'), checked: showIgnored, run: () => setShowIgnored(!showIgnored) },
              ])
            }
          />
        </ToolWindowActions>
      )}
      <Tree<FileNode>
        roots={roots}
        state={state}
        view={nodeView}
        searchText={(n) => n.name}
        multi
        ariaLabel={tr('Files', '文件')}
        dataAttrs={{ 'data-tool-window-focus': active, 'data-context': 'filesTree' }}
        onActivate={(n) => {
          if (!canOpen(n)) return false;
          open(n);
          return true;
        }}
        onSelectionChange={(nodes) => useTreeTarget.setState({ target: toTarget(nodes) })}
        onKeyDown={(e, nodes) => {
          const items = nodes.filter((n) => real(n) && n.path).map(itemOf);
          const mod = (isMac ? e.metaKey : e.ctrlKey) && !e.altKey && !e.shiftKey;
          const first = nodes.find(real) ?? roots[0];
          const run = ((): (() => unknown) | null => {
            // Ctrl+F4 关标签、Alt+F4 关窗口，不能当成打开。
            if (eventShortcut(e.nativeEvent) === 'F4') return () => nodes.filter(canOpen).forEach(open);
            if ((e.key === 'F2' && !mod) || (e.key === 'F6' && e.shiftKey)) return items.length === 1 ? () => renameItem(items[0]) : null;
            if (e.key === 'Delete' || (isMac && e.key === 'Backspace')) return items.length ? () => deleteItems(items) : null;
            if ((isMac ? mod && e.key === 'n' : e.altKey && e.key === 'Insert') && first) return () => newFile(directoryOf(first), false);
            if (!mod) return null;
            const k = e.key.toLowerCase();
            if (k === 'c' || k === 'x') return items.length ? () => copyItems(items, k === 'x') : null;
            return k === 'v' && first ? () => paste(directoryOf(first)) : null;
          })();
          if (!run) return;
          e.preventDefault();
          e.stopPropagation();
          void run();
        }}
        getDragPayload={(nodes) => {
          const items = nodes.filter((n) => real(n) && n.path).map(itemOf);
          return items.length ? { kind: 'files', data: items, label: items.length === 1 ? items[0].path.split('/').pop()! : tr(`${items.length} items`, `${items.length} 项`) } : null;
        }}
        resolveDrop={(p: DragPayload, n) => {
          if (p.kind !== 'files' || !n || !real(n)) return null;
          const dir = nodeId(n.root, directoryOf(n).path);
          const node = tree.current?.rows().find((r) => r.node.id === dir)?.node ?? null;
          return node && canMove(p.data, fileOf(node)) ? node : null;
        }}
        onDrop={(p, n) => void moveTo(p.data, fileOf(n))}
        onContextMenu={({ x, y, node: hit }) => {
          // 空白处的菜单作用于项目根。
          const node = hit ?? roots[0];
          if (!node || !real(node)) return;
          const chosen = tree.current!.rows().map((r) => r.node).filter((n) => state.selected.has(n.id) && real(n));
          openMenuAt({ left: x, right: x, top: y, bottom: y }, () => menu(chosen.includes(node) ? chosen : [node]));
        }}
        handleRef={tree}
      />
    </>
  );
}

function RevisionTreeView({ tree: { root, hash, title, source, state }, active }: { tree: RevisionTree; active: boolean }) {
  const dirs = source.use((s) => s.dirs);
  const roots = useMemo(() => buildTree([{ root, name: title }], dirs), [dirs]);
  const nodeView = useCallback((n: FileNode) => view(n), []);
  useLazyLoad(source, state, roots);
  const openAt = (n: FileNode) => services.openFile({ ref: { kind: 'revision', ...fileOf(n), rev: hash } });
  const editSource = (n: FileNode) => services.openFile({ ref: { kind: 'worktree', ...fileOf(n) } });
  return (
    <Tree<FileNode>
      roots={roots}
      state={state}
      view={nodeView}
      searchText={(n) => n.name}
      multi={false}
      ariaLabel={title}
      dataAttrs={{ 'data-tool-window-focus': active }}
      onActivate={(n) => {
        if (!canOpen(n)) return false;
        openAt(n);
        return true;
      }}
      onKeyDown={(e, [n]) => {
        if (eventShortcut(e.nativeEvent) !== 'F4' || !n || !canOpen(n)) return;
        e.preventDefault();
        editSource(n);
      }}
      onContextMenu={({ x, y, node: n }) => {
        if (!n || !real(n)) return;
        openMenuAt({ left: x, right: x, top: y, bottom: y }, [
          { text: tr('Show File at Revision', '显示修订处的文件'), disabled: !canOpen(n), run: () => openAt(n) },
          { text: tr('Edit Source', '编辑源文件'), icon: 'edit', shortcut: 'F4', disabled: !canOpen(n), run: () => editSource(n) },
          { text: tr('Compare with Local', '与本地比较'), icon: 'diff', disabled: !canOpen(n) && !isDirectory(n), run: () => (isDirectory(n) ? openDirectoryCompare(fileOf(n), hash, revText(hash)) : services.openDiff(requestOf([againstLocal(fileOf(n), hash, n.path, revText(hash))]))) },
          '-',
          { text: tr('Copy Path From Repository Root', '复制相对仓库根的路径'), icon: 'copy', disabled: !n.path, run: () => void services.copyToClipboard(n.path) },
        ]);
      }}
    />
  );
}
