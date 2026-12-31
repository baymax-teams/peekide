/** “运行”工具窗口：左侧是配置与自动发现的可运行项，右侧是选中项的控制台。 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { RunItem, RunSession, RunSuggestion, TestCase, TestSuite } from '@/api/contract';
import { useTabActive } from '@/app/toolWindowContext';
import { tr } from '@/i18n';
import { services } from '@/services';
import { notifyError } from '@/state/notifications';
import { setUiState, useUiState } from '@/state/settings';
import { Banner, Button, EmptyState, Icon, Link, Spinner, Splitter, Toolbar, confirm, openMenuAt } from '@/ui';
import type { MenuEntry, ToolbarItem } from '@/ui';
import { CodeEditor } from '@/ui/editor';
import type { CodeEditorHandle } from '@/ui/editor';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import { rpc } from '@/api/client';
import { canDebug } from '@/features/debug/store';
import { TerminalHost } from '@/features/terminal/TerminalHost';
import { TerminalPane } from '@/features/terminal/pane';
import { kindTitle } from '@/features/sdk/model';
import { ChoiceChips, SdkChip, chooseSdk, mainSdk } from './SdkChip';
import { RunConsole } from './console';
import { editConfig, importConfigs } from './editor';
import { declaredRun, extText } from '@/state/extensions';
import { chooseConfig, control, discover, isLive, isRun, keepConfig, reloadRuns, remove, restart, sessionOf, start, stop, useRuns } from './store';
import type { Target } from './store';
import { duration, noteText, phaseText, runError, stateIcon, summary, typeIcon } from './text';
import { StackText, openStack } from './StackTab';
import { TestResults } from './TestResults';
import './run.css';

interface Node extends TreeNodeLike<Node> {
  title?: string;
  /** 配置编号；临时会话用会话里的，自动发现的用来源拼出。 */
  configId?: string;
  item?: RunItem;
  session?: RunSession;
  suggestion?: RunSuggestion;
}

const SUGGESTED = 'suggested';
const suggestionId = (s: RunSuggestion) => `suggest:${s.source}:${s.name}`;
const guard = (p: Promise<unknown>) => void p.catch((e) => notifyError(tr('Operation Failed', '操作失败'), e));

export function RunView() {
  const { configs, sessions: all, suggestions, problems, selected, project } = useRuns();
  const sessions = useMemo(() => all.filter(isRun), [all]);
  const active = useTabActive();
  const [state] = useState(() => new TreeState());
  const [picked, setPicked] = useState<Node[]>([]);

  useEffect(() => {
    if (active && project && suggestions === null) void discover();
  }, [active, project, suggestions]);

  const roots = useMemo(() => buildTree(configs, sessions, suggestions), [configs, sessions, suggestions]);
  const view = useCallback((n: Node): NodeView => {
    if (n.children) return { icon: n.id === SUGGESTED ? 'suggestBulb' : 'folder', text: [{ text: n.title!, main: true }, { text: `  ${n.children.length}`, gray: true }] };
    const c = n.item ?? n.session?.config ?? n.suggestion!;
    const s = n.session;
    const run = { id: 'run', title: s && isLive(s) ? tr('Rerun', '重新运行') : tr('Run', '运行'), icon: s && isLive(s) ? 'rerun' : 'run', onClick: () => void launch(n) };
    const debug = canDebug(c) ? [{ id: 'debug', title: tr('Debug', '调试'), icon: 'debug', onClick: () => void launch(n, true) }] : [];
    return {
      icon: <span className="run-icons"><Icon name={stateIcon(s)} /><Icon name={typeIcon(c.type)} /></span>,
      text: [{ text: c.name, main: true }, ...(s && (isLive(s) || s.phase === 'exited') ? [{ text: `  ${[s.port && isLive(s) && `:${s.port}`, phaseText(s)].filter(Boolean).join('  ')}`, gray: true }] : [{ text: `  ${n.suggestion ? n.suggestion.source : summary(c)}`, gray: true }])],
      actions: s && isLive(s) ? [run, ...debug, { id: 'stop', title: tr('Stop', '停止'), icon: 'stopSquare', onClick: () => void stop([s]) }] : [run, ...debug],
      tooltip: summary(c),
    };
  }, []);

  // 别处要求显示某个配置时，树的选中项跟过去。
  useEffect(() => {
    if (!selected) return;
    const n = leaves(roots).find((x) => x.configId === selected);
    if (n && !state.selected.has(n.id)) {
      const g = roots.find((r) => r.children?.includes(n));
      if (g) state.setExpanded([g.id], true);
      state.select([n.id]);
    }
    if (n) setPicked((p) => (p.length > 1 && p.some((x) => x.id === n.id) ? p : [n]));
  }, [selected, roots]);

  const nodes = useMemo(() => {
    const all = leaves(roots);
    return picked.map((p) => all.find((n) => n.id === p.id)).filter((n) => !!n);
  }, [picked, roots]);
  const items = nodes.map((n) => n.item).filter((i) => !!i);
  const live = nodes.map((n) => n.session).filter((s) => !!s && isLive(s)) as RunSession[];
  const current = nodes[nodes.length - 1];

  const del = async () => {
    const names = items.map((i) => i.name).join('\n');
    const shared = items.some((i) => i.shared);
    const ok = await confirm({ title: tr('Delete Run Configurations', '删除运行配置'), message: `${names}${shared ? `\n\n${tr('Shared configurations are removed from the project file.', '共享的配置会从项目文件里删除。')}` : ''}`, type: 'warning', okText: tr('Delete', '删除'), danger: true });
    if (ok) await remove(items);
  };
  const menu = (n: Node): MenuEntry[] => {
    const s = n.session;
    const sdk = s && mainSdk(s);
    return [
      { text: tr('Run', '运行'), icon: 'run', run: () => nodes.forEach((x) => void launch(x)) },
      canDebug(n.item ?? n.session?.config ?? n.suggestion!) && { text: tr('Debug', '调试'), icon: 'debug', run: () => void launch(n, true) },
      { text: tr('Stop', '停止'), icon: 'stopSquare', disabled: !live.length, run: () => stop(live) },
      '-',
      n.item && { text: tr('Edit…', '编辑…'), icon: 'edit', run: () => editConfig(n.item!.id) },
      n.item?.temporary && { text: tr('Keep This Configuration', '保留此配置'), icon: 'save', run: () => guard(keepConfig(n.item!)) },
      n.item && { text: tr('Duplicate…', '复制一份…'), icon: 'copy', run: () => editConfig(null, { ...n.item!, id: '', name: `${n.item!.name} (2)` }) },
      n.item && { text: tr('Delete…', '删除…'), icon: 'delete', run: () => guard(del()) },
      !n.item && { text: tr('Save as Configuration…', '保存为配置…'), icon: 'save', run: () => editConfig(null, configOf(n)) },
      s && '-',
      sdk?.sdk && sdk.origin !== 'config' && { text: tr(`Change ${kindTitle(sdk.kind)} (${sdk.sdk.version})…`, `更换 ${kindTitle(sdk.kind)}（${sdk.sdk.version}）…`), run: () => void chooseSdk(sdk.kind, s) },
      s && { text: tr('Copy Command Line', '复制命令行'), disabled: !s.command, run: () => services.copyToClipboard(s.command) },
      s && !isLive(s) && { text: tr('Clear Result', '清除结果'), run: () => guard(rpc('run.remove', { session: s.id }).then(reloadRuns)) },
    ];
  };

  return (
    <Splitter
      direction="horizontal" unit="px" storageKey="run.listWidth" defaultSize={300} minFirst={180} minSecond={260} divider="line" className="run"
      first={
        <div className="run-side">
          <Toolbar
            label={tr('Run Configurations', '运行配置')}
            items={[
              { icon: 'run', text: tr('Run', '运行'), disabled: !nodes.length, run: () => nodes.forEach((n) => void launch(n)) },
              { icon: 'stopSquare', text: tr('Stop', '停止'), disabled: !live.length, run: () => void stop(live) },
              '-',
              { icon: 'add', text: tr('New Configuration…', '新建配置…'), run: () => editConfig(null) },
              { icon: 'edit', text: tr('Edit Configurations…', '编辑配置…'), run: () => editConfig(items[0]?.id ?? configs[0]?.id ?? null) },
              { icon: 'remove', text: tr('Delete…', '删除…'), disabled: !items.length, run: () => guard(del()) },
              { icon: 'import', text: tr('Import From Other Tools…', '从其他工具导入…'), run: () => void importConfigs() },
              { icon: 'refresh', text: tr('Look for Runnable Items Again', '重新查找可运行项'), run: () => (void reloadRuns(), void discover()) },
            ]}
          />
          {problems.length > 0 && <Banner type="warning">{problems.join('\n')}</Banner>}
          <Tree<Node>
            roots={roots}
            state={state}
            view={view}
            defaultExpanded={(n) => n.id !== SUGGESTED || !configs.length}
            multi
            ariaLabel={tr('Run Configurations', '运行配置')}
            dataAttrs={{ 'data-tool-window-focus': active, 'data-context': 'runTree' }}
            onSelectionChange={(l) => {
              const leaf = l.filter((n) => !n.children);
              setPicked(leaf);
              const last = leaf[leaf.length - 1];
              if (last) useRuns.setState({ selected: last.configId ?? null });
            }}
            onActivate={(n) => {
              if (n.children) return false;
              if (n.session && isLive(n.session)) return true;
              void launch(n);
              return true;
            }}
            onContextMenu={({ x, y, node }) => node && !node.children && openMenuAt({ left: x, right: x, top: y, bottom: y }, () => menu(node))}
            empty={suggestions === null ? <Spinner /> : tr('Nothing to run was found. Create a configuration to start.', '没有找到可以运行的内容，可以新建一个配置。')}
          />
        </div>
      }
      second={<Consoles sessions={sessions} current={current} visible={active} />}
    />
  );
}

const leaves = (roots: readonly Node[]) => roots.flatMap((r) => r.children ?? [r]);
const configOf = (n: Node) => {
  const { source: _s, shared: _h, temporary: _t, ...c } = (n.item ?? n.session?.config ?? n.suggestion!) as any;
  return { ...c, id: '' };
};

function launch(n: Node, debug = false) {
  if (n.item) {
    chooseConfig(n.item);
    return start({ id: n.item.id }, { debug });
  }
  if (n.session) return restart(n.session, { debug });
  const target: Target = { config: configOf(n), keep: true };
  return start(target, { debug });
}

function buildTree(configs: RunItem[], sessions: RunSession[], suggestions: RunSuggestion[] | null): Node[] {
  const out: Node[] = [];
  const temporary: Node[] = [];
  const folders = new Map<string, Node[]>();
  for (const item of configs) {
    const node: Node = { id: item.id, configId: item.id, item, session: sessionOf(sessions, item.id) };
    if (item.temporary) temporary.push(node);
    else if (!item.folder) out.push(node);
    else if (folders.has(item.folder)) folders.get(item.folder)!.push(node);
    else {
      const children = [node];
      folders.set(item.folder, children);
      out.push({ id: `folder:${item.folder}`, title: item.folder, children });
    }
  }
  const seen = new Set(configs.map((c) => c.id));
  for (const s of sessions) {
    if (seen.has(s.configId)) continue;
    seen.add(s.configId);
    temporary.push({ id: s.configId, configId: s.configId, session: sessionOf(sessions, s.configId) });
  }
  if (temporary.length) out.push({ id: 'temporary', title: tr('Temporary', '临时配置'), children: temporary });
  // 已经有对应配置或正在临时运行的，不再当作建议。
  const known = new Set([...configs, ...sessions.map((s) => s.config)].map((c) => `${c.type}:${summary(c)}:${c.cwd ?? ''}`));
  const fresh = (suggestions ?? []).filter((s) => !known.has(`${s.type}:${summary(s)}:${s.cwd ?? ''}`));
  if (fresh.length) out.push({ id: SUGGESTED, title: tr('Found in Project', '在项目中发现'), children: fresh.map((suggestion) => ({ id: suggestionId(suggestion), configId: suggestionId(suggestion), suggestion })) });
  return out;
}

// ── 控制台 ──

/** 看过的会话保持挂载，切换时滚动位置与选区都还在；数量有上限，旧的重新显示时再读一遍。 */
const KEEP = 6;

function Consoles({ sessions, current, visible }: { sessions: RunSession[]; current?: Node; visible: boolean }) {
  const shown = current?.session;
  const [seen, setSeen] = useState<string[]>([]);
  if (shown && seen[seen.length - 1] !== shown.id) setSeen([...seen.filter((id) => id !== shown.id), shown.id].slice(-KEEP));
  return (
    <div className="run-main">
      {!shown && <Idle node={current} />}
      {seen.map((id) => {
        const s = sessions.find((x) => x.id === id);
        const Pane = s?.config.terminal ? TerminalPaneView : SessionPane;
        return s && <Pane key={id} session={s} visible={visible && s === shown} hidden={s !== shown} />;
      })}
    </div>
  );
}

/** 单个会话的控制台，供调试窗口使用。 */
export function SessionConsole({ session, visible }: { session: RunSession; visible: boolean }) {
  const Pane = session.config.terminal ? TerminalPaneView : SessionPane;
  return <Pane session={session} visible={visible} hidden={false} />;
}

function Idle({ node }: { node?: Node }) {
  if (!node) return <EmptyState style={{ height: '100%' }} lines={[tr('Select what to run on the left', '在左侧选择要运行的内容')]} />;
  const c = node.item ?? node.suggestion;
  return (
    <EmptyState style={{ height: '100%' }} lines={[c ? c.name : '', c ? summary(c) : '', [{ link: tr('Run', '运行'), onClick: () => void launch(node) }, '  ', { link: node.item ? tr('Edit…', '编辑…') : tr('Save as Configuration…', '保存为配置…'), onClick: () => (node.item ? editConfig(node.item.id) : editConfig(null, configOf(node))) }]]} />
  );
}

/** 选了“在终端中运行”的程序用真正的终端显示，可以直接在里面输入。 */
function TerminalPaneView({ session: s, visible, hidden }: { session: RunSession; visible: boolean; hidden: boolean }) {
  const [pane, setPane] = useState<TerminalPane | null>(null);
  useEffect(() => {
    const p = new TerminalPane(
      {
        open: async () => {},
        // 应用自己写进去的说明行只有换行符。
        read: async (from) => {
          const r = await rpc('run.read', { session: s.id, from, wait: true });
          return { ...r, exit: null, chunks: r.chunks.map((c) => (c.stream === 'info' ? { text: noteText(c.text).replace(/\n/g, '\r\n') } : c)) };
        },
        write: (data) => rpc('run.write', { session: s.id, data }),
        resize: (cols, rows) => rpc('run.resize', { session: s.id, cols, rows }),
      },
      s.config.cwd ?? '',
    );
    setPane(p);
    return () => p.dispose();
  }, [s.id]);
  // 后端启动时还不知道窗口多大。
  useEffect(() => {
    if (pane && visible && isLive(s)) void rpc('run.resize', { session: s.id, cols: pane.term.cols, rows: pane.term.rows }).catch(() => {});
  }, [pane, visible, s.phase]);
  return (
    <div className="run-pane" hidden={hidden} data-session={s.id}>
      <SessionHead session={s} />
      <div className="run-console">{pane && <TerminalHost pane={pane} active={visible} />}</div>
      {s.phase === 'exited' && <Finished session={s} />}
    </div>
  );
}

/** 应用自己的按钮，例如热重载。 */
export const appControls = (s: RunSession): ToolbarItem[] =>
  isLive(s) ? (declaredRun(s.config.type)?.controls ?? []).filter((c) => s.controls?.includes(c.id)).map((c) => ({ icon: c.icon, text: extText(c.name), disabled: s.phase !== 'ready', run: () => guard(control(s, c.id)) })) : [];

function SessionHead({ session: s, items }: { session: RunSession; items?: ToolbarItem[] }) {
  const live = isLive(s);
  const java = live && (s.config.type === 'java' || s.config.type === 'jar');
  const dump = async () => openStack(await rpc('run.threadDump', { session: s.id }), tr(`Threads: ${s.name}`, `线程：${s.name}`));
  return (
    <div className="run-head">
      <Toolbar
        noOverflow
        label={s.name}
        items={[
          { icon: live ? 'rerun' : 'run', text: live ? tr('Rerun', '重新运行') : tr('Run', '运行'), run: () => void restart(s) },
          { icon: 'stopSquare', text: s.phase === 'stopping' ? tr('Force Stop', '强制停止') : tr('Stop', '停止'), disabled: !live, run: () => void stop([s]) },
          ...appControls(s),
          ...(java ? [{ icon: 'showAsTree', text: tr('Thread Dump', '线程转储'), run: () => guard(dump()) }] : []),
        ]}
      />
      <Icon name={stateIcon(s)} />
      <span className="run-name ellipsis">{s.name}</span>
      <span className="secondary run-phase">{phaseText(s)}</span>
      <Elapsed session={s} />
      <SdkChip session={s} />
      <ChoiceChips session={s} />
      {s.url && live && <Link href={s.url}>{s.url.replace(/^https?:\/\//, '')}</Link>}
      {s.debugPort && live && <span className="secondary">{tr(`debug port ${s.debugPort}`, `调试端口 ${s.debugPort}`)}</span>}
      <span className="tw-spacer" />
      {items && <Toolbar label={tr('Console', '控制台')} items={items} />}
    </div>
  );
}

function SessionPane({ session: s, visible, hidden }: { session: RunSession; visible: boolean; hidden: boolean }) {
  const [c] = useState(() => new RunConsole(s));
  const editor = useRef<CodeEditorHandle | null>(null);
  const [wrap] = useUiState('run.softWrap', false);
  const [folding] = useUiState('run.foldFrames', true);
  const [follow, setFollow] = useState(true);
  const [paused, setPaused] = useState(false);
  const [input, setInput] = useState<string | null>(null);
  const [suites, setSuites] = useState<TestSuite[] | null>(null);
  const [picked, setPicked] = useState<TestCase | null>(null);
  const live = isLive(s);
  useEffect(() => {
    if (s.phase === 'exited' && (s.config.type === 'maven' || s.config.type === 'gradle' || declaredRun(s.config.type)?.results)) rpc('run.tests', { session: s.id }).then(setSuites, () => {});
  }, [s.id, s.phase]);
  useEffect(() => {
    c.show(visible);
    return () => c.show(false);
  }, [c, visible]);
  useEffect(() => c.setFolding(folding), [c, folding]);
  c.onFollow = setFollow;
  const onReady = useCallback(
    (h: CodeEditorHandle | null) => {
      editor.current = h;
      if (h) c.attach(h.view);
      else c.detach();
    },
    [c],
  );
  const pause = (on: boolean) => {
    setPaused(on);
    c.setPaused(on);
  };
  const send = () => {
    if (input === null) return;
    guard(rpc('run.write', { session: s.id, data: `${input}\n` }));
    setInput('');
  };
  const menu = (): MenuEntry[] => {
    const v = editor.current!.view;
    const sel = v.state.selection.main;
    return [
      { text: tr('Copy', '复制'), icon: 'copy', disabled: sel.empty, run: () => services.copyToClipboard(v.state.sliceDoc(sel.from, sel.to)) },
      { text: tr('Copy All', '全部复制'), run: () => services.copyToClipboard(v.state.doc.toString()) },
      { text: tr('Find…', '查找…'), icon: 'search', run: () => editor.current!.openFind() },
      '-',
      { text: tr('Clear', '清空'), icon: 'delete', run: () => c.clear() },
    ];
  };
  const console_ = (
    <CodeEditor value="" readOnly lineNumbers={false} caretRow={false} softWrap={wrap} extensions={c.extension} onReady={onReady} ariaLabel={tr('Console', '控制台')} onContextMenu={(e) => (e.preventDefault(), openMenuAt({ left: e.clientX, right: e.clientX, top: e.clientY, bottom: e.clientY }, menu))} />
  );
  return (
    <div className="run-pane" hidden={hidden} data-session={s.id}>
      <SessionHead
        session={s}
        items={[
          { icon: paused ? 'resume' : 'pause', text: paused ? tr('Resume Output', '继续输出') : tr('Pause Output', '暂停输出'), checked: paused, disabled: !live && !paused, run: () => pause(!paused) },
          { icon: 'scrollToEnd', text: tr('Scroll to End', '滚动到末尾'), checked: follow, run: () => c.toEnd() },
          { icon: 'softWrap', text: tr('Soft-Wrap', '自动换行'), checked: wrap, run: () => setUiState('run.softWrap', !wrap) },
          { icon: 'stackFold', text: tr('Fold Internal Stack Frames', '折叠堆栈里的内部调用'), checked: folding, run: () => setUiState('run.foldFrames', !folding) },
          { icon: 'edit', text: tr('Send Input', '发送输入'), checked: input !== null, disabled: !live, run: () => setInput(input === null ? '' : null) },
          { icon: 'search', text: tr('Find…', '查找…'), run: () => editor.current?.openFind() },
          { icon: 'delete', text: tr('Clear', '清空'), run: () => guard(c.clear()) },
        ]}
      />
      <div className="run-console">
        {suites?.length ? (
          <Splitter
            direction="horizontal" storageKey="run.tests" defaultSize={0.42} minFirst={200} minSecond={200} divider="line"
            first={<TestResults session={s} suites={suites} onPick={setPicked} />}
            second={
              <div className="run-with-detail">
                {picked && (picked.detail || picked.message) && <div className="run-detail"><StackText value={[picked.message && !picked.detail?.includes(picked.message) ? picked.message : '', picked.detail ?? ''].filter(Boolean).join('\n')} label={picked.name} /></div>}
                <div className="run-with-detail" hidden={!!picked && !!(picked.detail || picked.message)}>{console_}</div>
              </div>
            }
          />
        ) : (
          console_
        )}
      </div>
      {input !== null && live && (
        <form
          className="run-input"
          onSubmit={(e) => {
            e.preventDefault();
            send();
          }}
        >
          <input autoFocus className="mono" value={input} spellCheck={false} onChange={(e) => setInput(e.target.value)} placeholder={tr('Type a line for the program and press Enter', '输入一行内容，按回车发给程序')} />
          <Button onClick={send}>{tr('Send', '发送')}</Button>
          <Button onClick={() => (guard(rpc('run.write', { session: s.id, data: null })), setInput(null))}>{tr('End Input', '结束输入')}</Button>
        </form>
      )}
      {s.phase === 'exited' && <Finished session={s} />}
    </div>
  );
}

function Finished({ session: s }: { session: RunSession }) {
  if (!s.error) return <div className="run-end secondary">{s.exitCode === null ? tr('The program was stopped', '程序已被停止') : tr(`Process finished with exit code ${s.exitCode}`, `进程已结束，退出代码 ${s.exitCode}`)}</div>;
  return (
    <Banner
      type="error"
      actions={[
        ...(s.error.code === 'sdkMissing' ? [{ text: tr('SDK Settings…', 'SDK 设置…'), run: () => void services.openSettings('sdk') }] : []),
        ...(useRuns.getState().configs.some((c) => c.id === s.configId) ? [{ text: tr('Edit Configuration…', '编辑配置…'), run: () => editConfig(s.configId) }] : []),
      ]}
    >
      {runError(s.error)}
    </Banner>
  );
}

/** 运行时长；结束后固定为总用时。 */
function Elapsed({ session: s }: { session: RunSession }) {
  const [, tick] = useState(0);
  useEffect(() => {
    if (s.ended) return;
    const t = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(t);
  }, [s.ended]);
  return <span className="secondary run-phase">{duration((s.ended ?? Date.now()) - s.started)}</span>;
}

