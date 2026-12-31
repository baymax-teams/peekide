/** 编辑单个断点、查看全部断点与异常断点、附加到进程。 */
import { useCallback, useEffect, useMemo, useState } from 'react';
import { pressed } from '@/actions/listKeys';
import { rpc, toRpcError } from '@/api/client';
import type { BreakpointState, OwnDebugLanguage, ExceptionPoint } from '@/api/contract';
import { tr } from '@/i18n';
import { services } from '@/services';
import { openDialog } from '@/state/dialogs';
import type { DialogProps } from '@/state/dialogs';
import { notifyError } from '@/state/notifications';
import { currentProject } from '@/state/project';
import { useUiState } from '@/state/settings';
import { Banner, Button, Checkbox, Dialog, EmptyState, IconButton, Select, Spinner, Splitter, TextField, prompt } from '@/ui';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import { breakpointIcon } from './editor';
import { debugLanguage, describeBreakpoint, removePoints, saveBreakpoint, useDebug } from './store';
import './debug.css';

const LOGS: Record<string, string> = { java: '"i=" + i', node: '`i=${i}`', python: 'f"i={i}"', go: 'i', rust: 'i' };

function Fields({ value: b, onChange, autoFocus }: { value: BreakpointState; onChange: (b: BreakpointState) => void; autoFocus?: boolean }) {
  const language = debugLanguage(b.file.path) ?? 'java';
  return (
    <div className="dbg-form">
      <Checkbox checked={b.enabled} onChange={(enabled) => onChange({ ...b, enabled })}>{tr('Enabled', '启用')}</Checkbox>
      <label>{tr('Condition:', '条件：')}</label>
      <TextField value={b.condition ?? ''} width="100%" mono autoFocus={autoFocus} placeholder="order.qty > 10" aria-label={tr('Condition:', '条件：')} onChange={(condition) => onChange({ ...b, condition: condition || undefined })} />
      <label>{tr('Log instead of stopping:', '不停下，只输出：')}</label>
      <TextField value={b.log ?? ''} width="100%" mono placeholder={LOGS[language] ?? 'i'} aria-label={tr('Log instead of stopping:', '不停下，只输出：')} onChange={(log) => onChange({ ...b, log: log || undefined })} />
      <label>{tr('Stop from hit number:', '从第几次命中起停下：')}</label>
      <TextField value={b.hits ? String(b.hits) : ''} width={90} inputMode="numeric" aria-label={tr('Stop from hit number:', '从第几次命中起停下：')} onChange={(v) => /^\d{0,6}$/.test(v) && onChange({ ...b, hits: Number(v) || undefined })} />
      {language === 'java' && <Checkbox checked={!!b.threadOnly} comment={tr('Other threads keep running', '其他线程继续运行')} onChange={(threadOnly) => onChange({ ...b, threadOnly: threadOnly || undefined })}>{tr('Suspend this thread only', '只挂起当前线程')}</Checkbox>}
    </div>
  );
}

/** 表达式写错时的说明里带着英文原文，前面加一句是哪一项。 */
async function store(b: BreakpointState): Promise<string | null> {
  try {
    await saveBreakpoint(b);
    return null;
  } catch (e) {
    return toRpcError(e).message;
  }
}

function EditDialog({ initial, close }: DialogProps<void> & { initial: BreakpointState }) {
  const [b, setB] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  return (
    <Dialog
      title={tr(`Breakpoint ${describeBreakpoint(b)}`, `断点 ${describeBreakpoint(b)}`)}
      width={460}
      onOk={async () => {
        const e = await store(b);
        if (e) setError(e);
        else close();
      }}
    >
      {error && <Banner type="error">{error}</Banner>}
      <Fields value={b} onChange={(x) => (setError(null), setB(x))} autoFocus />
    </Dialog>
  );
}
export const editBreakpoint = (b: BreakpointState) => openDialog(EditDialog, { initial: b });

// ── 全部断点 ──

interface Node extends TreeNodeLike<Node> {
  title?: string;
  point?: BreakpointState;
  exception?: ExceptionPoint;
}

function AllDialog() {
  const { breakpoints, exceptions } = useDebug();
  const [picked, setPicked] = useState<string | null>(breakpoints[0]?.id ?? exceptions[0]?.id ?? null);
  const [state] = useState(() => new TreeState());
  const [error, setError] = useState<string | null>(null);
  const roots = useMemo<Node[]>(
    () => [
      ...(breakpoints.length ? [{ id: 'lines', title: tr('Line Breakpoints', '行断点'), children: breakpoints.map((point) => ({ id: point.id, point })) }] : []),
      { id: 'exceptions', title: tr('Exception Breakpoints', '异常断点'), children: exceptions.map((exception) => ({ id: exception.id, exception })) },
    ],
    [breakpoints, exceptions],
  );
  const point = breakpoints.find((b) => b.id === picked);
  const exception = exceptions.find((b) => b.id === picked);
  const saveException = (item: Omit<ExceptionPoint, 'id'> & { id?: string }) => rpc('debug.setException', { project: currentProject().id, item }).then((r) => setPicked(r.id), (e) => notifyError(tr('Breakpoints', '断点'), e));
  const toggle = (n: Node) => (n.point ? void store({ ...n.point, enabled: !n.point.enabled }) : n.exception && void saveException({ ...n.exception, enabled: !n.exception.enabled }));
  const view = useCallback((n: Node): NodeView => {
    if (n.title) return { text: [{ text: n.title, main: true, bold: true }] };
    if (n.point) return { icon: breakpointIcon(n.point), check: { state: n.point.enabled ? 'on' : 'off' }, text: [{ text: describeBreakpoint(n.point), main: true }, ...(n.point.condition ? [{ text: `  ${n.point.condition}`, gray: true }] : [])], tooltip: n.point.file.path };
    const e = n.exception!;
    return { icon: e.enabled ? 'breakpoint' : 'breakpointOff', check: { state: e.enabled ? 'on' : 'off' }, text: [{ text: e.class ? e.class.split('.').pop()! : tr('Any exception', '任意异常'), main: true }, { text: `  ${[e.caught && tr('caught', '已捕获'), e.uncaught && tr('uncaught', '未捕获')].filter(Boolean).join(' · ')}`, gray: true }], tooltip: e.class || undefined };
  }, []);
  const addException = async () => {
    const name = await prompt({ title: tr('Add Exception Breakpoint', '添加异常断点'), message: tr('Exception class. Java needs the full name; for Node.js and Python give the name alone, such as TypeError; for Go and Rust write panic:', '异常的类名。Java 写完整类名；Node.js、Python 只写名字，如 TypeError；Go、Rust 写 panic：'), placeholder: 'java.lang.NullPointerException', mono: true, width: 460, validate: (v) => (/^[\w$]+(\.[\w$]+)*$/.test(v.trim()) ? null : tr('Not a class name', '不是类名')) });
    if (name) await saveException({ class: name.trim(), caught: true, uncaught: true, enabled: true });
  };
  return (
    <Dialog title={tr('Breakpoints', '断点')} width={760} height={480} sizeKey="debug.breakpoints" noPadding>
      <Splitter
        direction="horizontal" unit="px" storageKey="debug.pointsWidth" defaultSize={300} minFirst={180} minSecond={280} divider="line" className="dbg-all"
        first={
          <div className="run-side">
            <div className="rce-tools">
              <IconButton icon="add" text={tr('Add Exception Breakpoint…', '添加异常断点…')} onClick={() => void addException()} />
              <IconButton icon="remove" text={tr('Remove', '删除')} disabled={!point && !exception} onClick={() => picked && void removePoints([picked])} />
            </div>
            <Tree<Node>
              roots={roots} state={state} view={view} defaultExpanded multi={false} ariaLabel={tr('Breakpoints', '断点')}
              onSelectionChange={([n]) => (setError(null), setPicked(n && !n.title ? n.id : null))}
              onToggleCheck={(l) => l.forEach(toggle)}
              onActivate={(n) => {
                if (!n.point) return false;
                services.openFile({ ref: { kind: 'worktree', ...n.point.file }, line: n.point.line });
                return true;
              }}
              onKeyDown={(e) => {
                if (!pressed(e, 'list.delete') || !picked) return;
                e.preventDefault();
                void removePoints([picked]);
              }}
            />
          </div>
        }
        second={
          <div className="dbg-detail">
            {error && <Banner type="error">{error}</Banner>}
            {point && <LivePoint key={point.id} point={point} onError={setError} />}
            {exception && (
              <div className="dbg-form">
                <div className="mono selectable">{exception.class || tr('Any exception', '任意异常')}</div>
                <Checkbox checked={exception.enabled} onChange={(enabled) => void saveException({ ...exception, enabled })}>{tr('Enabled', '启用')}</Checkbox>
                <Checkbox checked={exception.caught} onChange={(caught) => void saveException({ ...exception, caught })} comment={exception.class ? undefined : tr('Libraries throw and catch exceptions internally, so this stops very often', '库的内部经常抛出又捕获异常，会停下很多次')}>{tr('Caught exceptions', '已捕获的异常')}</Checkbox>
                <Checkbox checked={exception.uncaught} onChange={(uncaught) => void saveException({ ...exception, uncaught })}>{tr('Uncaught exceptions', '未捕获的异常')}</Checkbox>
              </div>
            )}
            {!point && !exception && <EmptyState style={{ height: '100%' }} lines={[tr('Click next to a line number to set a breakpoint', '在行号旁单击即可设置断点')]} />}
          </div>
        }
      />
    </Dialog>
  );
}

/** 改动稍后生效，输入过程中写了一半的表达式不会报错打扰。 */
function LivePoint({ point, onError }: { point: BreakpointState; onError: (e: string | null) => void }) {
  const [b, setB] = useState(point);
  useEffect(() => {
    if (b === point || JSON.stringify({ ...b, bound: 0, actual: 0 }) === JSON.stringify({ ...point, bound: 0, actual: 0 })) return;
    const t = setTimeout(() => void store(b).then(onError), 500);
    return () => clearTimeout(t);
  }, [b]);
  return (
    <>
      <div className="dbg-where secondary">{b.file.path}:{b.line + 1}</div>
      <Fields value={b} onChange={setB} />
    </>
  );
}
export const showBreakpoints = () => openDialog(AllDialog, {});

// ── 附加 ──

/** 各语言惯用的端口与启动办法。Rust 没有让程序等着附加的惯例。 */
type Attachable = Exclude<OwnDebugLanguage, 'rust'>;
const HOW: Record<Attachable, { title: string; port: string; command: string }> = {
  java: { title: 'Java', port: '5005', command: 'java -agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:5005 …' },
  node: { title: 'Node.js', port: '9229', command: 'node --inspect=127.0.0.1:9229 …' },
  python: { title: 'Python', port: '5678', command: 'python -m debugpy --listen 127.0.0.1:5678 …' },
  go: { title: 'Go', port: '2345', command: 'dlv exec --headless --accept-multiclient --continue --listen=127.0.0.1:2345 ./app' },
};

function AttachDialog({ close }: DialogProps<void>) {
  const [language, setLanguage] = useUiState<Attachable>('debug.attachLanguage', 'java');
  const [list, setList] = useState<{ pid: number; name: string; port?: number }[] | null>(null);
  const [host, setHost] = useState('127.0.0.1');
  const [port, setPort] = useState(HOW[language].port);
  const project = currentProject().id;
  const load = () => {
    setList(null);
    rpc('debug.jvms', { project }).then(setList, () => setList([]));
  };
  useEffect(load, []);
  const attach = async (h: string, p: number, title?: string) => {
    try {
      await rpc('debug.attach', { project, host: h, port: p, title, language });
      close();
    } catch (e) {
      notifyError(tr('Cannot Attach', '无法附加'), e);
    }
  };
  const local = /^(127\.0\.0\.1|localhost|::1)$/.test(host.trim());
  const ready = !!host.trim() && Number(port) > 0 && Number(port) < 65536;
  return (
    <Dialog title={tr('Attach to a Running Program', '附加到正在运行的程序')} width={600} okText={tr('Attach', '附加')} okDisabled={!ready} onOk={() => void attach(host.trim(), Number(port))}>
      <div className="dbg-attach">
        <div className="dbg-address">
          <label>{tr('Language:', '语言：')}</label>
          <Select value={language} options={(Object.keys(HOW) as Attachable[]).map((l) => ({ value: l, label: HOW[l].title }))} onChange={(l) => (setLanguage(l as Attachable), setPort(HOW[l as Attachable].port))} aria-label={tr('Language', '语言')} />
        </div>
        {language === 'java' && <><div className="dbg-jvms">
          {!list ? <Spinner /> : !list.length ? <span className="secondary">{tr('No Java program is running on this computer', '这台电脑上没有正在运行的 Java 程序')}</span> : list.map((p) => (
            <div key={p.pid} className="dbg-jvm">
              <span className="ellipsis" title={p.name}>{p.name.split(/[\\/]/).pop()}</span>
              <span className="secondary">PID {p.pid}</span>
              {p.port ? <Button onClick={() => void attach('127.0.0.1', p.port!, p.name.split(/[\\/.]/).pop())}>{tr(`Attach (${p.port})`, `附加（${p.port}）`)}</Button> : <span className="secondary">{tr('no debug port', '没开调试端口')}</span>}
            </div>
          ))}
        </div>
        <Button variant="link" onClick={load}>{tr('Refresh', '刷新')}</Button></>}
        <div className="dbg-address">
          <label>{language === 'java' ? tr('Or connect to:', '或者连接到：') : tr('Connect to:', '连接到：')}</label>
          <TextField value={host} onChange={setHost} width={200} mono aria-label={tr('Host', '主机')} />
          <span>:</span>
          <TextField value={port} onChange={(v) => /^\d{0,5}$/.test(v) && setPort(v)} width={80} mono aria-label={tr('Port', '端口')} />
        </div>
        {!local && <Banner type="warning">{tr('The debug protocol has no encryption or authentication. Use it only on networks you trust.', '调试协议没有加密，也不验证身份，只应在可信的网络里使用。')}</Banner>}
        <div className="set-comment">{tr('A program can be attached only when it was started with a debug port, for example:', '只有启动时开了调试端口的程序才能附加，例如：')}<br /><code className="selectable">{HOW[language].command}</code></div>
      </div>
    </Dialog>
  );
}
export const showAttach = () => openDialog(AttachDialog, {});
