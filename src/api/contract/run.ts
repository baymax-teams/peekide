import type { FoundConfig, UnsupportedConfig } from './ide';
import type { FileId } from './changes';
import type { ProjectId, TaskArg } from './common';
import type { ResolvedSdk } from './sdk';

/** 主程序自己会做的；其余的由清单说明，见 ext.list。 */
export type BuiltInRun = 'java' | 'jar' | 'maven' | 'gradle' | 'npm' | 'node' | 'python' | 'go' | 'cargo' | 'shell' | 'compound';
export type RunType = BuiltInRun | (string & {});

/** 启动前任务：运行另一个配置，或执行一条命令。 */
export type RunStep = { config: string } | { command: string };

/**
 * 运行配置。各类型的字段见后端 `modules/run/config.rs`；取缺省值的字段不出现。
 * 字符串里可用 `${workspaceFolder}`、`${userHome}`、`${port}`、`${env:名称}`。
 */
export interface RunConfig {
  /** 新建时为空串；写在项目里的为 `shared:名称`；临时的为 `temp:…`。 */
  id: string;
  name: string;
  type: RunType;
  folder?: string;
  cwd?: string;
  env?: Record<string, string>;
  envFile?: string[];
  inheritEnv?: boolean;
  port?: number;
  autoPort?: boolean;
  url?: string;
  openUrl?: boolean;
  before?: RunStep[];
  allowParallel?: boolean;
  terminal?: boolean;
  stopTimeout?: number;
  encoding?: string;
  /** 从文件里直接运行时自动留下的，数量有限，旧的会让位；用户保存过就不再是。 */
  temporary?: boolean;
  /** 各类型自己的字段。 */
  [field: string]: any;
}

export type RunItem = RunConfig & { shared: boolean };
export type RunSuggestion = Omit<RunConfig, 'id'> & { source: string };

export type RunPhase = 'preparing' | 'running' | 'ready' | 'stopping' | 'exited';

export interface RunSession {
  id: string;
  configId: string;
  name: string;
  config: RunConfig;
  shared: boolean;
  /** 由同一个复合配置启动的一组。 */
  group: string | null;
  phase: RunPhase;
  pid: number | null;
  port: number | null;
  url: string | null;
  debug: boolean;
  debugPort: number | null;
  exitCode: number | null;
  error: { code: string; message: string; details?: any } | null;
  started: number;
  ended: number | null;
  /** 主程序的命令行；还没启动时为空。 */
  command: string;
  /** 用到的 SDK 与选它的依据，准备阶段就有。 */
  sdks: ResolvedSdk[];
  /** 运行前临时选的，例如哪台设备。 */
  choices: RunChosen[];
  /** 运行时有哪些按钮，phase 为 ready 时才能点；名字和图标见 ext.list。 */
  controls: string[];
}
export interface RunChosen {
  field: string;
  value: string;
  text: string;
}
export interface RunChoice {
  value: string;
  text: string;
  note?: string;
}

export interface ConsolePage {
  /** 大于请求的位置说明中间的内容已被丢弃。 */
  from: number;
  /** 下次从这里继续读。 */
  next: number;
  /** 目前的末尾；比 next 大说明还有积压。 */
  end: number;
  chunks: { stream: 'out' | 'err' | 'info'; text: string }[];
  truncated: boolean;
  /** 程序已结束；next 之后不会再有内容。 */
  ended: boolean;
}

export interface PortListener {
  port: number;
  address: string;
  pid: number;
  program: string;
}

export interface TestCase {
  name: string;
  class: string;
  /** error 是抛出了断言以外的异常。 */
  status: 'passed' | 'failed' | 'error' | 'skipped';
  /** 秒。 */
  time: number;
  message?: string;
  detail?: string;
  /** 写在哪里，行、列从 0 起；结果里没有说明时缺省。 */
  at?: { file: FileId; line: number; column: number };
}
export interface TestSuite {
  name: string;
  time: number;
  cases: TestCase[];
  file?: FileId;
}

export interface RunCommands {
  /** problems：配置文件里读不懂的条目，逐条说明。 */
  'run.list': { args: { project: ProjectId }; result: { configs: RunItem[]; problems: string[]; sessions: RunSession[] } };
  /** 新建或修改（按 id）。shared 为真时写进项目的 `.peekide/launch.json`。重名时 code=nameExists。 */
  'run.save': { args: { project: ProjectId; config: RunConfig; shared: boolean }; result: RunItem };
  'run.delete': { args: { project: ProjectId; id: string }; result: null };
  /**
   * 启动。同一配置正在运行时先停掉旧的，除非允许多开。复合配置返回多个会话。
   * 需要用户决定的情况以错误返回，确认后带对应选项重试：
   * untrustedRun（details={configs}，先调用 run.trust）、portBusy（{port, owner, name} → ignorePort）、
   * dependenciesMissing（{kind, path, command, name} → install 或 ignoreDependencies）、
   * debuggerMissing（{kind, name, path} → installDebugger，下载到 path；kind 为 debugpy、delve 或 codelldb）、
   * untrustedSdk（{kind, path}，用户同意后调用 sdk.approve）、choiceNeeded（{config, field}，用 run.choices 取选项、run.choose 记住）。
   */
  'run.start': {
    /** keep：留下一份临时配置，内容与已有的相同时就用已有的。 */
    args: { project: ProjectId; id?: string; config?: RunConfig; keep?: boolean; options?: { debug?: boolean; ignorePort?: boolean; install?: boolean; ignoreDependencies?: boolean; installDebugger?: boolean } };
    result: { sessions: string[] };
  };
  /** 请求程序自行退出，超过配置的时间再强制结束；force 或再次调用则立即强制。 */
  'run.stop': { args: { session: string; force?: boolean }; result: null };
  /** 从列表移除已结束的会话。 */
  'run.remove': { args: { session: string }; result: null };
  /** 读取 from 之后的输出。wait 时没有新内容会等待（最长 20 秒），因此要串行调用。 */
  'run.read': { args: { session: string; from: number; wait?: boolean }; result: ConsolePage };
  'run.clear': { args: { session: string }; result: null };
  /** 写入标准输入；data 为 null 表示输入结束。 */
  'run.write': { args: { session: string; data: string | null }; result: null };
  'run.resize': { args: { session: string; cols: number; rows: number }; result: null };
  /** 运行清单里的命令，得到这一栏可以选什么。可能要几秒，可取消。会有 untrustedSdk、sdkMissing、choicesFailed（message 为程序的输出）。 */
  'run.choices': { args: { project: ProjectId; config: RunConfig; field: string } & TaskArg; result: RunChoice[] };
  /** 记住选择，按类型和工作目录分开，不写进配置；value 为空表示忘掉。 */
  'run.choose': { args: { project: ProjectId; config: RunConfig; field: string; value: string; text: string }; result: null };
  /** 点了运行中的按钮。 */
  'run.control': { args: { session: string; id: string }; result: null };
  /** 运行结束后的测试结果，来自 Maven、Gradle 留下的报告，或清单里说明的结果文件；没有时为空。 */
  'run.tests': { args: { session: string }; result: TestSuite[] };
  /** JVM 的线程转储；只对直接启动的 Java 程序有效。错误码 notRunning、notJava、noJstack、timeout、dumpFailed。 */
  'run.threadDump': { args: { session: string }; result: string };
  'run.discover': { args: { project: ProjectId }; result: RunSuggestion[] };
  /** 运行某个文件的配置；不能运行时为 null。 */
  'run.forFile': { args: { project: ProjectId; file: FileId }; result: Omit<RunConfig, 'id'> | null };
  /** 文件里可以直接运行的位置，line 从 0 起。text 缺省为磁盘内容。 */
  'run.gutter': { args: { project: ProjectId; file: FileId; text?: string }; result: { line: number; config: Omit<RunConfig, 'id'> }[] };
  /** 记住用户已看过并同意运行这些来自项目的配置；内容变化后要重新确认。 */
  'run.trust': { args: { project: ProjectId; configs: RunConfig[] }; result: null };
  /** 不带 names 时列出 IDEA、Claude、VS Code 里可以导入的；带 names 时导入为个人配置，同名的跳过。 */
  'run.import': {
    args: { project: ProjectId; names?: string[] };
    result: { items: FoundConfig[]; unsupported: UnsupportedConfig[] } | { added: number };
  };
  /** 项目里的 Maven / Gradle 模块目录，相对项目目录。 */
  'run.modules': { args: { project: ProjectId }; result: string[] };
  'ports.list': { args: {}; result: PortListener[] };
  /** 结束占用端口的进程；已经不是它占用时什么都不做。失败时 code=killFailed。 */
  'ports.kill': { args: { port: number; pid: number }; result: null };
}

export interface RunEvents {
  /** 配置有增删改。 */
  'run.changed': { project: ProjectId };
  /** 某个项目的全部会话；任一状态变化时推送。 */
  'run.sessions': { project: ProjectId; sessions: RunSession[] };
}
