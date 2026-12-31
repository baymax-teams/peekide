/** “调试”工具窗口：调用栈、变量与监视、控制按钮、程序的控制台。 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { pressed } from '@/actions/listKeys';
import { rpc } from '@/api/client';
import type { DebugAt, DebugFrame, DebugSession, DebugThread, DebugVar, RunSession } from '@/api/contract';
import { useTabActive } from '@/app/toolWindowContext';
import { SessionConsole, appControls } from '@/features/run/RunView';
import { useRuns } from '@/features/run/store';
import { tr } from '@/i18n';
import { services } from '@/services';
import { useUiState } from '@/state/settings';
import { EmptyState, Select, Splitter, Tabs, TextField, Toolbar, openMenuAt } from '@/ui';
import type { MenuEntry } from '@/ui';
import { Tree, TreeState } from '@/ui/tree';
import { showAttach, showBreakpoints } from './BreakpointsDialog';
import { showValue } from './EvaluateDialog';
import { at, control, currentSession, moreFrames, quiet, selectFrame, selectSession, sessionError, setMuted, showThread, useDebug } from './store';
import { addWatch, editValue, evalError, removeWatch, useVarTree, varMenu, varView } from './values';
import { buildVars, flatten } from './variables';
import type { Loaded, VarNode } from './variables';
import './debug.css';

export function DebugView() {
  const s = useDebug();
  const session = currentSession(s);
  const visible = useTabActive();
  const [tab, setTab] = useUiState<'debugger' | 'console'>('debug.tab', 'debugger');
  const runs = useRuns((r) => r.sessions);
  const run = runs.find((x) => x.id === session?.run);
  const early = notAttached(runs, s.sessions, session);
  if (early) return <SessionConsole key={early.id} session={early} visible={visible} />;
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
            { action: 'debug.executionPoint' }, { action: 'debug.stepOver' }, { action: 'debug.stepInto' }, { action: 'debug.stepOut' }, { action: 'debug.runToCursor' }, { action: 'debug.evaluate' },
            '-',
            ...(session.language === 'java' ? [{ action: 'debug.hotSwap' }] : []),
            ...(run ? appControls(run) : []),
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

/** 编译、准备期间，或者没能启动的：调试器还没接上，先看程序自己的输出。正在调试别的时不打断。有的先启动、边编译边等，也算。 */
export function notAttached(runs: readonly RunSession[], sessions: readonly DebugSession[], current: DebugSession | null): RunSession | undefined {
  if (current && current.phase !== 'ended' && current.phase !== 'connecting') return undefined;
  const last = runs.filter((r) => r.debug && !sessions.some((d) => d.run === r.id && (d.attached || d.error))).sort((a, b) => b.started - a.started)[0];
  const shown = current && runs.find((r) => r.id === current.run);
  return last && !(shown && shown.started > last.started) ? last : undefined;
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
    { text: tr('Copy Stack', '复制调用栈'), icon: 'copy', run: () => services.copyToClipboard(frames.map((x) => `\tat ${x.class && `${x.class}.`}${x.method}(${x.source ?? 'Unknown Source'}${x.line === undefined ? '' : `:${x.line + 1}`})`).join('\n')) },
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
            <span className="ellipsis">{f.method}{f.line === undefined ? '' : `:${f.line + 1}`}{f.class && `, ${f.class}`}</span>
            {f.source && <span className="secondary">{f.source}</span>}
          </div>
        ))}
        {frames.length < total && <div className="dbg-frame"><button type="button" className="link" onClick={() => void moreFrames()}>{tr(`${total - frames.length} more frames`, `还有 ${total - frames.length} 帧`)}</button></div>}
      </div>
    </div>
  );
}

// ── 变量 ──

function Variables() {
  const s = useDebug();
  const here = at(s);
  const [vars, setVars] = useState<{ at: DebugAt; list: DebugVar[] } | null>(null);
  const [watches, setWatchValues] = useState<{ v: DebugVar; error?: string }[]>([]);
  const [input, setInput] = useState('');
  const [state] = useState(() => new TreeState());
  /** 上一次停下时的值。 */
  const before = useRef<{ stop: number; values: ReadonlyMap<string, string> }>({ stop: 0, values: new Map() });
  const shown = useRef<VarNode[]>([]);

  // 停下、换帧或改了值：重新读取；旧内容留到新的到达，避免闪烁。
  useEffect(() => {
    if (!here) return;
    let live = true;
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
    })();
    return () => {
      live = false;
    };
  }, [here?.session, here?.stop, here?.thread, here?.frame, s.version]);

  const build = useCallback((loaded: Loaded) => [...buildWatches(watches, loaded, before.current.values), ...buildVars(vars?.list ?? [], loaded, before.current.values)], [vars, watches]);
  const roots = useVarTree(vars?.at ?? null, state, build);
  shown.current = roots;
  const add = () => {
    const e = input.trim();
    if (!e) return;
    addWatch(e);
    setInput('');
  };
  return (
    <div className="dbg-vars">
      <TextField value={input} onChange={setInput} width="100%" mono placeholder={tr('Evaluate an expression and press Enter to watch it', '输入表达式，按回车求值并加入监视')} aria-label={tr('Evaluate', '求值')} data-debug-evaluate onKeyDown={(e) => e.key === 'Enter' && add()} />
      <div className="dbg-tree">
        <Tree<VarNode>
          roots={roots} state={state} view={varView} defaultExpanded={false} multi={false} searchText={(n) => n.v.name} ariaLabel={tr('Variables', '变量')}
          dataAttrs={{ 'data-context': 'debugVariables' }}
          onActivate={(n) => {
            if (n.v.ref || !n.v.set) return false;
            void editValue(n);
            return true;
          }}
          onKeyDown={(e, [n]) => {
            if (!n) return;
            if (pressed(e, 'list.edit') && n.v.set) void editValue(n);
            else if (pressed(e, 'list.delete') && n.watch !== undefined) removeWatch(n.watch);
            else return;
            e.preventDefault();
          }}
          onContextMenu={({ x, y, node }) => {
            const menu = node && varMenu(node, showValue);
            if (menu) openMenuAt({ left: x, right: x, top: y, bottom: y }, menu);
          }}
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
