/** 断点与调试会话的前端镜像，以及控制命令。 */
import { create } from 'zustand';
import { on, rpc, toRpcError } from '@/api/client';
import type { BreakpointState, DebugAt, DebugFrame, DebugLanguage, DebugSession, ExceptionPoint, FileId, OwnDebugLanguage, RunConfig } from '@/api/contract';
import { tr } from '@/i18n';
import { services } from '@/services';
import { fileKey } from '@/state/changes';
import { activateToolWindow, setToolWindowVisible, useLayout } from '@/state/layout';
import { notify, notifyError } from '@/state/notifications';
import { declaredDebuggable, declaredDebugger } from '@/state/extensions';
import { languageOn } from '@/state/languages';
import { currentProject, keepStore, useProject } from '@/state/project';
import { settled } from '@/state/settled';
import { confirm } from '@/ui';

interface State {
  breakpoints: BreakpointState[];
  exceptions: ExceptionPoint[];
  muted: boolean;
  watches: string[];
  sessions: DebugSession[];
  /** 正在看的会话、线程与帧。 */
  current: string | null;
  thread: string | null;
  frames: DebugFrame[];
  total: number;
  frame: number;
  /** 递增以要求变量窗口重新读取：改了值、求值有了副作用。 */
  version: number;
}
const EMPTY: State = { breakpoints: [], exceptions: [], muted: false, watches: [], sessions: [], current: null, thread: null, frames: [], total: 0, frame: 0, version: 0 };
export const useDebug = create<State>(() => EMPTY);
keepStore(useDebug);

const isLive = (s: DebugSession) => s.phase !== 'ended';
export const currentSession = (s: State = useDebug.getState()) => s.sessions.find((x) => x.id === s.current) ?? null;
/** 停下时正在看的位置；程序在运行时为 null。 */
export function at(s: State = useDebug.getState()): DebugAt | null {
  const x = currentSession(s);
  return x?.stop && s.thread ? { session: x.id, stop: x.stop.seq, thread: s.thread, frame: s.frame } : null;
}
export const currentFrame = (s: State = useDebug.getState()): DebugFrame | null => (currentSession(s)?.stop ? (s.frames[s.frame] ?? null) : null);

/** 程序已经恢复时，迟到的请求不算错误。 */
export const quiet = (e: unknown) => ['resumed', 'debuggeeGone', 'notFound'].includes(toRpcError(e).code);
const fail = (title: string) => (e: unknown) => void (quiet(e) || notifyError(title, e));

// ── 断点 ──

let reading = 0;
/** 监视改过几次（存好也算一次），以及还有几次没存好。 */
let watchEdits = 0;
let savingWatches = 0;
async function loadPoints() {
  const project = useProject.getState().project?.id;
  if (!project) return;
  const [turn, edits] = [++reading, watchEdits];
  const r = await rpc('debug.points', { project }).catch(() => null);
  // 先发的后到，用后发的。
  if (!r || turn !== reading || useProject.getState().project?.id !== project) return;
  const { watches, ...points } = r;
  // 读的时候监视又改过，回答里的是旧的，不能盖回来。
  useDebug.setState(edits === watchEdits && !savingWatches ? { ...points, watches } : points);
}

const LANGUAGES: [RegExp, OwnDebugLanguage][] = [
  [/\.(java|kt|groovy|scala)$/i, 'java'],
  [/\.[cm]?[jt]sx?$/i, 'node'],
  [/\.pyw?$/i, 'python'],
  [/\.go$/i, 'go'],
  [/\.rs$/i, 'rust'],
];
/** 文件归哪种语言的调试器管；不能打断点的为 null。 */
export function debugLanguage(path: string): DebugLanguage | null {
  const l = LANGUAGES.find(([re]) => re.test(path))?.[1] ?? declaredDebugger(path);
  return l && languageOn(l) ? l : null;
}

/** 正在生效的断点改动。刚删掉断点就按继续时要等它，否则程序又停在同一处。 */
let changing: Promise<unknown> = Promise.resolve();
function change<T>(work: Promise<T>): Promise<T> {
  changing = Promise.allSettled([changing, work]);
  return work;
}

export async function toggleBreakpoint(file: FileId, line: number) {
  const project = currentProject().id;
  const old = useDebug.getState().breakpoints.find((b) => fileKey(b.file) === fileKey(file) && b.line === line);
  try {
    if (old) await change(rpc('debug.removeBreakpoints', { project, ids: [old.id] }));
    else await change(rpc('debug.setBreakpoint', { project, breakpoint: { file: { root: file.root, path: file.path }, line, enabled: true } }));
  } catch (e) {
    fail(tr('Cannot Set the Breakpoint', '无法设置断点'))(e);
  }
}
export function saveBreakpoint(b: BreakpointState) {
  const { bound: _b, actual: _a, ...breakpoint } = b;
  return change(rpc('debug.setBreakpoint', { project: currentProject().id, breakpoint }));
}
export const removePoints = (ids: string[]) => change(rpc('debug.removeBreakpoints', { project: currentProject().id, ids })).catch(fail(tr('Cannot Remove the Breakpoint', '无法删除断点')));
export const setMuted = (muted: boolean) => change(rpc('debug.setMuted', { project: currentProject().id, muted })).catch(fail(tr('Breakpoints', '断点')));
export function setWatches(watches: string[]) {
  watchEdits++;
  savingWatches++;
  useDebug.setState((s) => ({ watches, version: s.version + 1 }));
  void rpc('debug.setWatches', { project: currentProject().id, watches }).catch(() => {}).finally(() => (watchEdits++, savingWatches--));
}

export const describeBreakpoint = (b: BreakpointState) => `${b.file.path.split('/').pop()}:${b.line + 1}`;

// ── 会话 ──

let loading = 0;
async function loadSessions() {
  const project = useProject.getState().project?.id;
  if (!project) return;
  const turn = ++loading;
  const sessions = await rpc('debug.sessions', { project }).catch(() => null);
  if (!sessions || turn !== loading || useProject.getState().project?.id !== project) return;
  const old = useDebug.getState();
  // 刚停下的会话要给用户看，其余情况保持原来看的那个。
  const fresh = sessions.find((s) => s.stop && old.sessions.find((x) => x.id === s.id)?.stop?.seq !== s.stop.seq);
  const kept = sessions.find((s) => s.id === old.current);
  const current = fresh ?? (kept && isLive(kept) ? kept : (sessions.filter(isLive).pop() ?? kept ?? sessions[sessions.length - 1] ?? null));
  useDebug.setState({ sessions, current: current?.id ?? null, ...(current?.stop ? null : { frames: [], total: 0, thread: null, frame: 0 }) });
  for (const s of sessions) {
    const before = old.sessions.find((x) => x.id === s.id);
    if (s.error && before && !before.error) notify({ type: 'error', title: tr(`Cannot Debug “${s.title}”`, `无法调试“${s.title}”`), content: sessionError(s.error) });
  }
  if (fresh?.stop) {
    if (fresh.stop.reason.kind === 'breakpoint' && fresh.stop.reason.error) notify({ type: 'warning', key: 'debug.condition', title: tr('Breakpoint Condition Failed', '断点条件出错'), content: fresh.stop.reason.error });
    await showThread(fresh.stop.thread, true);
    activateDebug();
  }
}
export function sessionError(e: { code: string; message: string }): string {
  if (e.code === 'noHandshake') return tr('The port does not answer as a Java debug port, or another debugger is already attached', '这个端口不是 Java 调试端口，或者已经有别的调试器连着');
  if (e.code === 'notNode') return tr('The port does not answer as a Node.js debug port', '这个端口不是 Node.js 调试端口');
  if (e.code === 'notPython') return tr('The port does not answer as a debugpy port', '这个端口不是 debugpy 的调试端口');
  if (e.code === 'notDelve') return tr('The port does not answer as a Delve port', '这个端口不是 Delve 的调试端口');
  if (e.code === 'noConnection') return tr(`Nothing is listening there. ${e.message}`, `没有程序在监听这个端口。${e.message}`);
  return e.message;
}

/** 停下时打开调试窗口。焦点在编辑器里就留在那里，方便接着按单步键；已经在调试窗口里输入表达式时也不打断。 */
function activateDebug() {
  if (!document.activeElement?.closest('[data-editor-area], [data-tool-window="debug"]')) return activateToolWindow('debug');
  if (!useLayout.getState().visible.debug) setToolWindowVisible('debug', true);
}

export async function showThread(thread: string, navigate: boolean) {
  const s = currentSession();
  if (!s?.stop) return;
  const { seq } = s.stop;
  try {
    const { frames, total } = await rpc('debug.frames', { session: s.id, stop: seq, thread });
    if (currentSession()?.stop?.seq !== seq) return;
    // 停在库代码里时先给看自己的代码；异常抛出处、单步的位置除外。Go 与 Rust 的 panic 总是停在运行时里，由清单说明的也不知道会停在哪。
    const own = frames.findIndex((f) => f.file);
    const { kind } = s.stop.reason;
    const frame = (kind === 'pause' || (kind === 'exception' && !['java', 'node', 'python'].includes(s.language))) && own > 0 ? own : 0;
    useDebug.setState((x) => ({ thread, frames, total, frame, version: x.version + 1 }));
    if (navigate) openFrame(frames[frame] ?? null);
  } catch (e) {
    fail(tr('Cannot Read the Call Stack', '无法读取调用栈'))(e);
  }
}
/** 回到程序停下的地方：别的线程、别的帧看远了，或者翻到了别的文件。 */
export async function showExecutionPoint() {
  const s = currentSession();
  if (!s?.stop) return;
  await showThread(s.stop.thread, true);
  if (!currentFrame()?.file) notify({ type: 'warning', key: 'debug.executionPoint', content: tr('The program stopped in code without a source file. The call stack shows where.', '程序停在没有源码的地方，位置见调用栈。') });
  activateDebug();
}
export async function moreFrames() {
  const a = at();
  if (!a) return;
  const { frames } = useDebug.getState();
  const r = await rpc('debug.frames', { ...a, start: frames.length, count: 200 }).catch(() => null);
  if (r && at()?.stop === a.stop) useDebug.setState({ frames: [...frames, ...r.frames] });
}
export function selectFrame(index: number) {
  useDebug.setState((s) => ({ frame: index, version: s.version + 1 }));
  openFrame(useDebug.getState().frames[index]);
}
export function selectSession(id: string) {
  useDebug.setState({ current: id, frames: [], total: 0, thread: null, frame: 0 });
  const s = currentSession();
  if (s?.stop) void showThread(s.stop.thread, true);
}
function openFrame(f: DebugFrame | null) {
  if (f?.file && f.line !== undefined) services.openFile({ ref: { kind: 'worktree', ...f.file }, line: f.line });
}

const act = (title: string, run: (session: string) => Promise<unknown>) => async () => {
  await changing;
  const s = currentSession();
  if (s && isLive(s)) await run(s.id).catch(fail(title));
};
const step = (kind: 'into' | 'over' | 'out') => act(tr('Cannot Step', '无法单步'), (session) => rpc('debug.step', { session, kind }));
export const control = {
  resume: act(tr('Cannot Resume', '无法继续'), (session) => rpc('debug.resume', { session })),
  pause: act(tr('Cannot Pause', '无法暂停'), (session) => rpc('debug.pause', { session })),
  over: step('over'),
  into: step('into'),
  out: step('out'),
  detach: act(tr('Cannot Disconnect', '无法断开'), (session) => rpc('debug.detach', { session })),
  runTo: (file: FileId, line: number) =>
    act(tr('Run to Cursor', '运行到光标处'), (session) =>
      rpc('debug.runTo', { session, file: { root: file.root, path: file.path }, line }).catch((e) => {
        if (toRpcError(e).code !== 'noCode') throw e;
        notify({ type: 'warning', key: 'debug.runTo', content: tr('There is no executable code on this line, or the code is not loaded yet', '这一行没有可执行的代码，或者代码还没有加载') });
      }),
    )(),
  popFrame: async (frame: number) => {
    const s = currentSession();
    if (!s?.stop) return;
    await rpc('debug.popFrame', { session: s.id, frame }).catch(fail(tr('Cannot Drop the Frame', '无法丢弃这一帧')));
  },
  hotSwap: async () => {
    const s = currentSession();
    if (!s) return;
    try {
      const { classes } = await rpc('debug.hotSwap', { session: s.id, build: true });
      notify({ key: 'debug.swap', content: classes.length ? tr(`Replaced ${classes.length} classes: ${classes.slice(0, 5).join(', ')}`, `已替换 ${classes.length} 个类：${classes.slice(0, 5).join('、')}`) : tr('No class has changed', '没有变化的类') });
    } catch (e) {
      const err = toRpcError(e);
      if (err.code === 'buildFailed') return notifyError(tr('Compilation Failed', '编译失败'), err);
      const again = await confirm({ title: tr('Cannot Replace the Classes', '无法替换类'), message: `${swapReason(err.message)}\n\n${tr('Restart the program to apply the changes.', '需要重新启动程序才能生效。')}`, type: 'warning', okText: s.run ? tr('Restart', '重新启动') : tr('OK', '确定') });
      if (again && s.run) void restartRun(s.run);
    }
  },
};
const SWAP: Record<string, () => string> = {
  'Methods cannot be added while running': () => tr('Methods were added', '新增了方法'),
  'Methods cannot be deleted while running': () => tr('Methods were removed', '删除了方法'),
  'Fields cannot be changed while running': () => tr('Fields were added, removed or changed', '增删或修改了字段'),
  'The superclass or interfaces cannot be changed while running': () => tr('The superclass or interfaces were changed', '改变了父类或接口'),
  'Method modifiers cannot be changed while running': () => tr('Method modifiers were changed', '改变了方法的修饰符'),
  'Class modifiers cannot be changed while running': () => tr('Class modifiers were changed', '改变了类的修饰符'),
};
/** 标准 JVM 只允许改方法体。 */
const swapReason = (m: string) => (SWAP[m] ? tr(`${SWAP[m]()}. Java can only replace method bodies while running.`, `${SWAP[m]()}。Java 运行时只能替换方法体里的代码。`) : m);

let restartRun: (id: string) => Promise<unknown> = async () => {};
export const onRestart = (f: typeof restartRun) => void (restartRun = f);

/** 可以断点调试的配置，与后端的判断一致。 */
export function canDebug(c: Omit<RunConfig, 'id'>): boolean {
  if (c.type === 'java' || c.type === 'jar' || c.type === 'node' || c.type === 'python' || c.type === 'go') return true;
  if (declaredDebuggable(c)) return true;
  if (c.type === 'cargo') return ['', 'run', 'r', 'test', 't'].includes(String(c.command ?? '').trim());
  if (c.type === 'npm') return ['', 'run', 'test', 'start', 'exec'].includes(String(c.command ?? '').trim());
  if (c.type === 'maven') return ((c.goals ?? []) as string[]).some((g) => ['test', 'package', 'verify', 'install', 'integration-test', 'surefire:test'].includes(g) || g.endsWith('spring-boot:run'));
  if (c.type === 'gradle') return ((c.tasks ?? []) as string[]).some((t) => ['test', 'run', 'bootRun'].includes(t.split(':').pop()!));
  return false;
}

export function initDebug() {
  const mine = (e: { project: string }) => e.project === useProject.getState().project?.id;
  // 类陆续加载、断点陆续生效、循环里的日志断点，每秒能来上千次。第一次马上读，停下来时才跟得上；接着来的攒成一次。
  const reload = () => Promise.all([loadSessions(), loadPoints()]);
  const later = settled(reload, 100, 200);
  let recent = 0;
  on('debug.changed', (e) => {
    if (!mine(e)) return;
    const now = Date.now();
    if (now - recent < 200) return later();
    recent = now;
    void reload();
  });
  on('debug.breakpoints', (e) => mine(e) && void loadPoints());
  let last: string | undefined;
  const follow = () => {
    const id = useProject.getState().project?.id;
    if (id === last) return;
    last = id;
    useDebug.setState(EMPTY);
    void loadPoints();
    void loadSessions();
  };
  useProject.subscribe(follow);
  follow();
}
