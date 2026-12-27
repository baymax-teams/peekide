/** “调试”工具窗口：调用栈、变量与监视、控制按钮、程序的控制台。 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { rpc, toRpcError } from '@/api/client';
import type { DebugAt, DebugFrame, DebugSession, DebugThread, DebugVar } from '@/api/contract';
import { useTabActive } from '@/app/toolWindowContext';
import { SessionConsole } from '@/features/run/RunView';
import { useRuns } from '@/features/run/store';
import { tr } from '@/i18n';
import { services } from '@/services';
import { notifyError } from '@/state/notifications';
import { useUiState } from '@/state/settings';
import { EmptyState, Select, Splitter, Tabs, TextField, Toolbar, messageBox, openMenuAt, prompt } from '@/ui';
import type { MenuEntry } from '@/ui';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TextFragment } from '@/ui/tree';
import { showAttach, showBreakpoints } from './BreakpointsDialog';
import { at, control, currentSession, moreFrames, quiet, selectFrame, selectSession, sessionError, setMuted, setWatches, showThread, useDebug } from './store';
import { buildVars, flatten, sameAt } from './variables';
import type { Loaded, VarNode } from './variables';
import './debug.css';

export function DebugView() {
  const s = useDebug();
  const session = currentSession(s);
  const visible = useTabActive();
  const [tab, setTab] = useUiState<'debugger' | 'console'>('debug.tab', 'debugger');
  const run = useRuns((r) => r.sessions.find((x) => x.id === session?.run));
  if (!session) {
    return (
      <EmptyState
        style={{ height: '100%' }}
        lines={[tr('Nothing is being debugged', '没有正在调试的程序'), tr('Click next to a line number to set a breakpoint, then start with Debug', '在行号旁单击设置断点，再点“调试”启动'), [{ link: tr('Attach to a running program…', '附加到正在运行的程序…'), onClick: () => void showAttach() }]]}
      />
    );
  }
  const live = session.phase !== 'ended';
  const stopped = !!session.stop;
  return (
    <div className="dbg">
      <div className="dbg-bar">
        <Toolbar
          label={tr('Debugger', '调试')}
          items={[
            stopped ? { action: 'debug.resume' } : { action: 'debug.pause' },
            session.run ? { action: 'debug.stop' } : { icon: 'detach', text: tr('Disconnect', '断开'), disabled: !live, run: () => void control.detach() },
            '-',
            { action: 'debug.stepOver' }, { action: 'debug.stepInto' }, { action: 'debug.stepOut' }, { action: 'debug.runToCursor' },
            '-',
            ...(session.language === 'java' ? [{ action: 'debug.hotSwap' }] : []),
            { icon: 'viewBreakpoints', text: tr('View Breakpoints…', '查看断点…'), run: () => void showBreakpoints() },
            { icon: 'muteBreakpoints', text: tr('Mute Breakpoints', '忽略全部断点'), checked: s.muted, run: () => void setMuted(!s.muted) },
          ]}
        />
        {s.sessions.length > 1 ? <Select value={session.id} options={s.sessions.map((x) => ({ value: x.id, label: `${x.title}${x.phase === 'ended' ? tr(' (ended)', '（已结束）') : ''}` }))} onChange={selectSession} aria-label={tr('Session', '会话')} /> : <b className="ellipsis">{session.title}</b>}
        <span className={session.stop?.reason.kind === 'exception' ? 'dbg-status dbg-bad ellipsis' : 'dbg-status secondary ellipsis'} title={statusText(session)}>{statusText(session)}</span>
        <span className="tw-spacer" />
        <Tabs variant="tool" tabs={[{ id: 'debugger', title: tr('Debugger', '调试器'), closable: false }, { id: 'console', title: tr('Console', '控制台'), closable: false }]} active={tab} onSelect={(t) => setTab(t as typeof tab)} onClose={() => {}} label={tr('Views', '视图')} />
      </div>
      <div className="dbg-body" hidden={tab !== 'debugger'}>
        <Splitter
          direction="horizontal" storageKey="debug.split" defaultSize={0.36} minFirst={180} minSecond={240} divider="line"
          first={<Frames session={session} />}
          second={stopped ? <Variables /> : <EmptyState style={{ height: '100%' }} lines={[live ? tr('The program is running', '程序正在运行') : tr('The program has ended', '程序已结束')]} />}
        />
      </div>
      {tab === 'console' && <div className="dbg-body">{run ? <SessionConsole key={run.id} session={run} visible={visible} /> : <pre className="dbg-log selectable">{session.log.join('\n') || tr('An attached program has no console here. Output of logging breakpoints appears in this place.', '附加上去的程序没有控制台；日志断点的输出会显示在这里。')}</pre>}</div>}
    </div>
  );
}

function statusText(s: DebugSession): string {
  if (s.phase === 'connecting') return tr('Waiting for the program…', '等待程序启动…');
  if (s.phase === 'ended') return s.error ? sessionError(s.error) : tr('Ended', '已结束');
  const r = s.stop?.reason;
  if (!r) return tr('Running', '运行中');
  if (r.kind === 'exception') return `${r.class}${r.message ? `: ${r.message}` : ''}${r.caught ? '' : tr(' (uncaught)', '（未捕获）')}`;
  if (r.kind === 'breakpoint') return r.error ? tr(`Stopped: the condition failed (${r.error})`, `已停下：条件求值出错（${r.error}）`) : tr('Stopped at a breakpoint', '停在断点');
  return tr('Paused', '已暂停');
}

// ── 调用栈 ──

/** 停下之前在做什么。列出来的线程都已暂停，正常执行中的不用标。 */
const STATES = (): Record<DebugThread['state'], string> => ({ finished: tr('finished', '已结束'), running: '', sleeping: tr('sleeping', '休眠'), blocked: tr('blocked', '被锁挡住'), waiting: tr('waiting', '等待') });

function Frames({ session }: { session: DebugSession }) {
  const { frames, total, frame, thread } = useDebug();
  const [threads, setThreads] = useState<DebugThread[]>([]);
  const list = useRef<HTMLDivElement>(null);
  const seq = session.stop?.seq;
  useEffect(() => {
    if (!seq) return setThreads([]);
    let live = true;
    rpc('debug.threads', { session: session.id }).then((t) => live && setThreads(t.filter((x) => x.suspended && x.state !== 'finished')), () => {});
    return () => {
      live = false;
    };
  }, [session.id, seq]);
  useEffect(() => {
    list.current?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' });
  }, [frame, frames]);
  if (!seq) return <div className="dbg-frames" />;
  const menu = (f: DebugFrame): MenuEntry[] => [
    { text: tr('Drop Frame', '丢弃这一帧'), disabled: !session.capabilities?.popFrames || f.index >= total - 1, run: () => control.popFrame(f.index) },
    { text: tr('Copy Stack', '复制调用栈'), icon: 'copy', run: () => services.copyToClipboard(frames.map((x) => `\tat ${x.class}.${x.method}(${x.source ?? 'Unknown Source'}${x.line === undefined ? '' : `:${x.line + 1}`})`).join('\n')) },
  ];
  return (
    <div className="dbg-frames">
      <Select value={thread ?? ''} options={threads.map((t) => ({ value: t.id, label: `${t.name}  ${STATES()[t.state]}`.trim() }))} onChange={(t) => void showThread(t, true)} aria-label={tr('Thread', '线程')} />
      <div
        ref={list} className="dbg-list" role="listbox" tabIndex={0} aria-label={tr('Call Stack', '调用栈')} data-tool-window-focus
        onKeyDown={(e) => {
          const d = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0;
          if (!d || !frames[frame + d]) return;
          e.preventDefault();
          selectFrame(frame + d);
        }}
      >
        {frames.map((f, i) => (
          <div
            key={i} role="option" aria-selected={i === frame} className={`dbg-frame${f.file ? '' : ' secondary'}`} onClick={() => selectFrame(i)}
            onContextMenu={(e) => {
              e.preventDefault();
              openMenuAt({ left: e.clientX, right: e.clientX, top: e.clientY, bottom: e.clientY }, () => menu(f));
            }}
          >
            <span className="ellipsis">{f.method}{f.line === undefined ? '' : `:${f.line + 1}`}, {f.class}</span>
            {f.source && <span className="secondary">{f.source}</span>}
          </div>
        ))}
        {frames.length < total && <div className="dbg-frame"><button type="button" className="link" onClick={() => void moreFrames()}>{tr(`${total - frames.length} more frames`, `还有 ${total - frames.length} 帧`)}</button></div>}
      </div>
    </div>
  );
}

// ── 变量 ──

/** 一组变量的名字；闭包后面可能跟着函数名。 */
function scopeName(name: string): string {
  const [kind, ...rest] = name.split(' ');
  const known: Record<string, string> = { closure: tr('closure', '闭包'), module: tr('module', '模块'), class: tr('classes', '类'), entries: tr('entries', '各项'), prototype: tr('prototype', '原型') };
  return [known[kind] ?? kind, ...rest].join(' ');
}

const evalError = (e: unknown) => {
  const x = toRpcError(e);
  if (x.code === 'threw') return tr(`Threw ${x.message}`, `抛出 ${x.message}`);
  if (x.code === 'invokeTimeout') return tr('The method did not return in time. It may be waiting for a lock held by another suspended thread', '方法没有及时返回，可能在等别的线程持有的锁');
  return x.message;
};

function Variables() {
  const s = useDebug();
  const here = at(s);
  const [vars, setVars] = useState<{ at: DebugAt; list: DebugVar[] } | null>(null);
  const [watches, setWatchValues] = useState<{ v: DebugVar; error?: string }[]>([]);
  const [loaded, setLoaded] = useState<{ at: DebugAt; map: Loaded }>({ at: here!, map: new Map() });
  const [input, setInput] = useState('');
  const [state] = useState(() => new TreeState());
  /** 上一次停下时的值。 */
  const before = useRef<{ stop: number; values: ReadonlyMap<string, string> }>({ stop: 0, values: new Map() });
  const shown = useRef<VarNode[]>([]);
  const pending = useRef(new Set<string>());

  // 停下、换帧或改了值：重新读取；旧内容留到新的到达，避免闪烁。
  useEffect(() => {
    if (!here) return;
    let live = true;
    pending.current.clear();
    void (async () => {
      const list = await rpc('debug.variables', here).catch(() => null);
      const values: { v: DebugVar; error?: string }[] = [];
      for (const w of s.watches) {
        if (!live) return;
        try {
          values.push({ v: { ...(await rpc('debug.evaluate', { ...here, expression: w })), name: w } });
        } catch (e) {
          if (quiet(e)) return;
          values.push({ v: { name: w, type: '', value: '', kind: 'local' }, error: evalError(e) });
        }
      }
      if (!live || !list) return;
      if (before.current.stop !== here.stop) before.current = { stop: here.stop, values: flatten(shown.current) };
      setVars({ at: here, list });
      setWatchValues(values);
      setLoaded({ at: here, map: new Map() });
    })();
    return () => {
      live = false;
    };
  }, [here?.session, here?.stop, here?.thread, here?.frame, s.version]);

  const roots = useMemo(() => [...buildWatches(watches, loaded.map, before.current.values), ...buildVars(vars?.list ?? [], loaded.map, before.current.values)], [vars, watches, loaded]);
  shown.current = roots;

  // 展开着的节点按需读取内容。
  useEffect(() => {
    const check = () => {
      const now = at();
      if (!now || !vars || !sameAt(now, vars.at) || !sameAt(loaded.at, vars.at)) return;
      const walk = (nodes: readonly VarNode[]) => {
        for (const n of nodes) {
          if (!n.v.ref || !state.isExpanded(n, false)) continue;
          if (n.children?.[0]?.loading) {
            if (pending.current.has(n.id)) continue;
            pending.current.add(n.id);
            rpc('debug.children', { ...now, ref: n.v.ref }).then(
              (list) => setLoaded((l) => (sameAt(l.at, now) ? { at: l.at, map: new Map(l.map).set(n.id, list) } : l)),
              (e) => quiet(e) || setLoaded((l) => (sameAt(l.at, now) ? { at: l.at, map: new Map(l.map).set(n.id, [{ name: evalError(e), type: '', value: '', kind: 'note' }]) } : l)),
            );
          } else walk(n.children ?? []);
        }
      };
      walk(roots);
    };
    check();
    return state.subscribe(check);
  }, [roots, state, vars, loaded]);

  const text = async (n: VarNode, ref: string) => {
    const now = at();
    if (!now) return;
    try {
      const value = await rpc('debug.text', { ...now, ref });
      await messageBox({ title: n.v.name, type: 'info', message: <pre className="dbg-text selectable">{value}</pre> });
    } catch (e) {
      if (!quiet(e)) notifyError(tr('Cannot Read the Value', '无法读取'), new Error(evalError(e)));
    }
  };
  const edit = async (n: VarNode) => {
    const expression = await prompt({ title: tr('Set Value', '修改值'), message: tr(`New value of ${n.v.name} (any expression):`, `${n.v.name} 的新值（可以是任意表达式）：`), value: n.v.value.length < 200 ? n.v.value : '', mono: true, width: 440 });
    const now = at();
    if (expression === undefined || !now) return;
    try {
      await rpc('debug.setValue', { ...now, target: n.v.set!, expression });
      useDebug.setState((x) => ({ version: x.version + 1 }));
    } catch (e) {
      if (!quiet(e)) notifyError(tr('Cannot Set the Value', '无法修改'), new Error(evalError(e)));
    }
  };
  const view = useCallback((n: VarNode): NodeView => {
    if (n.loading) return { text: [{ text: '…', gray: true }] };
    const { v } = n;
    if (v.kind === 'note' && v.name === 'noLocals') return { icon: 'info', text: [{ text: tr('Local variables are not in the class file. Compile with -g to see them.', '类文件里没有局部变量信息，编译时加上 -g 才能看到。'), gray: true }] };
    if (v.kind === 'note' && !v.ref) return { text: [{ text: v.name, color: 'var(--fg-error)' }] };
    if (v.kind === 'note') return { text: [{ text: tr('internal fields', '内部字段'), gray: true }, { text: `  ${v.type}`, gray: true }] };
    if (v.kind === 'scope') return { text: [{ text: scopeName(v.name), gray: true }, { text: v.type ? `  ${v.type}` : '', gray: true }] };
    if (v.kind === 'static' && v.ref?.startsWith('static:')) return { text: [{ text: 'static', gray: true }, { text: `  ${v.type}`, gray: true }] };
    if (v.kind === 'more') return { text: [{ text: tr(v.name, `还有 ${v.name.split(' ')[0]} 项`), gray: true }] };
    const parts: TextFragment[] = [{ text: v.name, className: 'dbg-name', main: true }];
    if (n.error) parts.push({ text: `  ${n.error}`, color: 'var(--fg-error)' });
    else parts.push({ text: ' = ' }, { text: v.value, className: n.changed ? 'dbg-value dbg-changed' : 'dbg-value' }, { text: v.type ? `  ${v.type}` : '', gray: true });
    const actions = [
      ...(v.lazy ? [{ id: 'text', title: v.path === undefined ? tr('Call toString()', '调用 toString()') : tr('Run the getter', '运行取值方法'), text: v.path === undefined ? 'toString()' : tr('get value', '取值'), onClick: () => void text(n, v.lazy!) }] : []),
      ...(v.long ? [{ id: 'long', title: tr('Show the full text', '查看完整内容'), text: tr('full text', '完整内容'), onClick: () => void text(n, v.long!), always: true }] : []),
      ...(n.watch !== undefined ? [{ id: 'remove', title: tr('Remove Watch', '移除监视'), icon: 'closeSmall', onClick: () => setWatches(useDebug.getState().watches.filter((_, i) => i !== n.watch)) }] : []),
    ];
    return { icon: n.watch !== undefined ? 'search' : undefined, text: parts, actions };
  }, []);
  const menu = (n: VarNode): MenuEntry[] => [
    { text: tr('Set Value…', '修改值…'), icon: 'edit', shortcut: 'F2', disabled: !n.v.set, run: () => edit(n) },
    { text: tr('Copy Value', '复制值'), icon: 'copy', run: () => services.copyToClipboard(n.v.value) },
    { text: tr('Copy Name', '复制名称'), run: () => services.copyToClipboard(n.v.name) },
    '-',
    n.watch === undefined ? { text: tr('Add to Watches', '加入监视'), disabled: !n.path, run: () => setWatches([...useDebug.getState().watches, n.path!]) } : { text: tr('Remove Watch', '移除监视'), run: () => setWatches(useDebug.getState().watches.filter((_, i) => i !== n.watch)) },
  ];
  const add = () => {
    const e = input.trim();
    if (!e) return;
    if (!s.watches.includes(e)) setWatches([...s.watches, e]);
    else useDebug.setState((x) => ({ version: x.version + 1 }));
    setInput('');
  };
  return (
    <div className="dbg-vars">
      <TextField value={input} onChange={setInput} width="100%" mono placeholder={tr('Evaluate an expression and press Enter to watch it', '输入表达式，按回车求值并加入监视')} aria-label={tr('Evaluate', '求值')} data-debug-evaluate onKeyDown={(e) => e.key === 'Enter' && add()} />
      <div className="dbg-tree">
        <Tree<VarNode>
          roots={roots} state={state} view={view} defaultExpanded={false} multi={false} searchText={(n) => n.v.name} ariaLabel={tr('Variables', '变量')}
          dataAttrs={{ 'data-context': 'debugVariables' }}
          onActivate={(n) => {
            if (n.v.ref || !n.v.set) return false;
            void edit(n);
            return true;
          }}
          onKeyDown={(e, [n]) => {
            if (!n) return;
            if (e.key === 'F2' && n.v.set) void edit(n);
            else if (e.key === 'Delete' && n.watch !== undefined) setWatches(s.watches.filter((_, i) => i !== n.watch));
            else return;
            e.preventDefault();
          }}
          onContextMenu={({ x, y, node }) => node && !node.loading && node.v.kind !== 'note' && node.v.kind !== 'more' && node.v.kind !== 'scope' && openMenuAt({ left: x, right: x, top: y, bottom: y }, () => menu(node))}
          empty=""
        />
      </div>
    </div>
  );
}

/** 监视的表达式：编号加前缀，避免与同名变量混在一起。 */
function buildWatches(list: readonly { v: DebugVar; error?: string }[], loaded: Loaded, before: ReadonlyMap<string, string>): VarNode[] {
  return list.map(({ v, error }, i) => {
    const root: VarNode = { id: 'watch', v, path: undefined };
    const [n] = buildVars([v], loaded, before, root);
    return { ...n, watch: i, error, path: v.name };
  });
}
