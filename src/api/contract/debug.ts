import type { FileId } from './changes';
import type { ProjectId } from './common';

export interface Breakpoint {
  id: string;
  file: FileId;
  /** 0 起。 */
  line: number;
  enabled: boolean;
  condition?: string;
  /** 命中时把这个表达式的值写进控制台，不停下。 */
  log?: string;
  /** 第几次命中才停。 */
  hits?: number;
  /** 只挂起当前线程。 */
  threadOnly?: boolean;
}
/** 正在调试时才有 bound：是否已经生效（类还没加载、这一行没有代码时为 false）；actual 为实际停下的行。 */
export type BreakpointState = Breakpoint & { bound?: boolean; actual?: number | null };
export interface ExceptionPoint {
  id: string;
  /** 完整类名；空为任意异常。 */
  class: string;
  caught: boolean;
  uncaught: boolean;
  enabled: boolean;
}

export type StopReason =
  | { kind: 'breakpoint'; id: string; /** 条件求值失败的原因。 */ error?: string }
  | { kind: 'exception'; class: string; message: string; caught: boolean }
  | { kind: 'step' | 'goto' | 'pause' };

export type OwnDebugLanguage = 'java' | 'node' | 'python' | 'go' | 'rust';
/** 自带的几种，或者扩展清单里某个调试器的编号。 */
export type DebugLanguage = OwnDebugLanguage | (string & {});
export interface DebugSession {
  id: string;
  language: DebugLanguage;
  /** 对应的运行会话；附加上去的没有。 */
  run: string | null;
  title: string;
  address: string;
  phase: 'connecting' | 'running' | 'suspended' | 'ended';
  /** 连上过；没有的话程序可能还在编译，或者没编译过。 */
  attached: boolean;
  error: { code: string; message: string } | null;
  capabilities: { popFrames: boolean; hotSwap: boolean; version: string } | null;
  /** seq 每停一次加一；程序恢复后，旧的 seq 会得到 code=resumed。 */
  stop: { seq: number; thread: string; /** 所有线程都停下了。 */ whole: boolean; reason: StopReason } | null;
  /** 附加的程序没有控制台，日志断点的输出在这里。 */
  log: string[];
}
export interface DebugThread {
  id: string;
  name: string;
  state: 'finished' | 'running' | 'sleeping' | 'blocked' | 'waiting';
  suspended: boolean;
  current: boolean;
}
export interface DebugFrame {
  index: number;
  class: string;
  method: string;
  /** 0 起。 */
  line?: number;
  /** 所在方法的第一行。 */
  from?: number;
  source?: string;
  /** 项目里的源文件；库里的代码没有。 */
  file?: FileId;
}
export interface DebugVar {
  name: string;
  type: string;
  value: string;
  /** scope 为一组变量：闭包、模块、Map 的各项等，name 说明是哪一种。 */
  kind: 'this' | 'arg' | 'local' | 'field' | 'static' | 'element' | 'entry' | 'more' | 'note' | 'scope';
  /** 可以展开。 */
  ref?: string;
  /** 可以修改；传给 debug.setValue 的 target。 */
  set?: string;
  /** 有 toString()，要用户点了才调用；传给 debug.text。 */
  lazy?: string;
  /** value 只是开头一段；完整内容用 debug.text 取。 */
  long?: string;
  /** 取到它的完整表达式。Java 不给，由界面拼。 */
  path?: string;
  /** 可以用 debug.table 看成表格。 */
  table?: boolean;
}
/** 表格类的值的一页。单元格都是给人看的文字，过长的截断。 */
export interface DebugTable {
  /** 留着的值的编号，翻页凭它取。只在这一次停下期间有效。 */
  ref: string;
  type: string;
  /** 全部行数。 */
  total: number;
  /** 全部列数；很宽时 columns 只有前面一部分。 */
  width: number;
  columns: string[];
  numeric: boolean[];
  /** 各行的序号、键或索引。 */
  index: string[];
  rows: string[][];
}
/** 停下时的某一帧。 */
export interface DebugAt {
  session: string;
  stop: number;
  thread: string;
  frame: number;
}

export interface DebugCommands {
  'debug.points': { args: { project: ProjectId }; result: { breakpoints: BreakpointState[]; exceptions: ExceptionPoint[]; muted: boolean; watches: string[] } };
  /** id 为空时新建；同一行只保留一个。表达式写错时 code=syntax。 */
  'debug.setBreakpoint': { args: { project: ProjectId; breakpoint: Omit<Breakpoint, 'id'> & { id?: string } }; result: Breakpoint };
  /** 断点与异常断点都可以。 */
  'debug.removeBreakpoints': { args: { project: ProjectId; ids: string[] }; result: null };
  /** 编辑文件后断点所在的新行；null 为那一行被删掉了。 */
  'debug.moveBreakpoints': { args: { project: ProjectId; lines: Record<string, number | null> }; result: null };
  'debug.setException': { args: { project: ProjectId; item: Omit<ExceptionPoint, 'id'> & { id?: string } }; result: ExceptionPoint };
  'debug.setMuted': { args: { project: ProjectId; muted: boolean }; result: null };
  'debug.setWatches': { args: { project: ProjectId; watches: string[] }; result: null };

  'debug.sessions': { args: { project: ProjectId }; result: DebugSession[] };
  /** 本机正在运行的 Java 程序；没有 port 的启动时没开调试端口，附加不上。 */
  'debug.jvms': { args: { project: ProjectId }; result: { pid: number; name: string; port?: number }[] };
  'debug.attach': { args: { project: ProjectId; host: string; port: number; title?: string; language?: DebugLanguage }; result: DebugSession };
  /** 断开调试器，程序继续运行。 */
  'debug.detach': { args: { session: string }; result: null };
  'debug.resume': { args: { session: string }; result: null };
  'debug.pause': { args: { session: string }; result: null };
  'debug.step': { args: { session: string; kind: 'into' | 'over' | 'out' }; result: null };
  /** 那一行没有代码或类还没加载时 code=noCode。 */
  'debug.runTo': { args: { session: string; file: FileId; line: number }; result: null };
  /** 丢弃这一帧及它上面的，回到调用处。 */
  'debug.popFrame': { args: { session: string; frame: number }; result: null };

  'debug.threads': { args: { session: string }; result: DebugThread[] };
  'debug.frames': { args: Omit<DebugAt, 'frame'> & { start?: number; count?: number }; result: { frames: DebugFrame[]; total: number } };
  'debug.variables': { args: DebugAt; result: DebugVar[] };
  'debug.children': { args: DebugAt & { ref: string }; result: DebugVar[] };
  /** 错误码 syntax、eval、threw（程序抛出异常）、invokeTimeout。pure 时只算不会调用方法的，否则 code=notPure。 */
  'debug.evaluate': { args: DebugAt & { expression: string; pure?: boolean }; result: DebugVar };
  'debug.setValue': { args: DebugAt & { target: string; expression: string }; result: DebugVar };
  'debug.text': { args: DebugAt & { ref: string }; result: string };
  /** 取 [from, from + count) 行。第一次给表达式，之后给上次返回的 ref，不会再执行一遍。Python、JavaScript 才有。错误码同 debug.evaluate，另有 notTable（message 为类型）。 */
  'debug.table': { args: DebugAt & ({ expression: string } | { ref: string }) & { from: number; count: number }; result: DebugTable };
  /** 不再翻页了，放掉留着的值。 */
  'debug.dropTable': { args: DebugAt & { ref: string }; result: null };
  /** 把重新编译过的类换进程序。build 为先编译；失败时 code=buildFailed。改动超出 JVM 允许的范围时说明原因。 */
  'debug.hotSwap': { args: { session: string; build?: boolean }; result: { classes: string[] } };
}

export interface DebugEvents {
  /** 会话的状态变化。 */
  'debug.changed': { project: ProjectId };
  /** 断点或它们的生效情况变化。 */
  'debug.breakpoints': { project: ProjectId };
}
