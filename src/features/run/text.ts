/** 运行相关的文案：类型名称、状态、错误说明。 */
import type { BuiltInRun, RunConfig, RunSession, RunType } from '@/api/contract';
import { translateError } from '@/api/errorText';
import { displayPath } from '@/app/paths';
import { kindTitle } from '@/features/sdk/model';
import { tr } from '@/i18n';
import { appliesHere, declaredRun, declaredRuns, extText } from '@/state/extensions';
import { runTypeOn } from '@/state/languages';
import { fileIcon } from '@/ui';
import type { ConfirmOptions } from '@/ui';
import { joinArgs } from './args';

/** 主程序自己会做的类型。 */
export const RUN_TYPES: BuiltInRun[] = ['java', 'jar', 'maven', 'gradle', 'npm', 'node', 'python', 'go', 'cargo', 'shell', 'compound'];

/** 新建时可以选的：内置的，加上这个项目用得上的；关掉的语言不列。`used`：项目里已经有的、建议过的类型，放在前面。 */
export const runTypes = (used: readonly string[] = []): RunType[] => {
  const more = declaredRuns().filter(appliesHere).map((r) => r.type);
  const all = [...more, ...RUN_TYPES].filter(runTypeOn);
  const first = all.filter((t) => more.includes(t) || used.includes(t));
  return [...first, ...all.filter((t) => !first.includes(t))];
};
/** 这个版本会不会做；不会的只能看，不能改内容。 */
export const isKnown = (t: RunType) => (RUN_TYPES as RunType[]).includes(t) || !!declaredRun(t);

export const typeTitle = (t: RunType): string => {
  const d = declaredRun(t);
  if (d) return extText(d.name);
  const own: Record<string, string> = {
    java: tr('Java Class', 'Java 类'), jar: tr('JAR File', 'JAR 文件'), maven: 'Maven', gradle: 'Gradle', npm: 'npm', node: 'Node.js', python: 'Python',
    go: 'Go', cargo: 'Cargo', shell: tr('Command', '命令'), compound: tr('Compound', '复合'),
  };
  return own[t] ?? t;
};

const SAMPLE: Record<string, string> = { java: 'A.java', jar: 'a.jar', maven: 'pom.xml', gradle: 'build.gradle', npm: 'package.json', node: 'a.js', python: 'a.py', go: 'a.go', cargo: 'a.rs' };
export const typeIcon = (t: RunType): string => declaredRun(t)?.image ?? (t === 'shell' ? 'terminal' : t === 'compound' ? 'folders' : fileIcon(SAMPLE[t] ?? 'a'));

/** 一行话说明会运行什么。 */
export function summary(c: Omit<RunConfig, 'id'>): string {
  switch (c.type) {
    case 'java': return c.mainClass ?? '';
    case 'jar': return c.jar ?? '';
    case 'maven': return `mvn ${joinArgs(c.goals)}`;
    case 'gradle': return `gradle ${joinArgs(c.tasks)}`;
    case 'npm': return [c.manager ?? 'npm', c.command ?? 'run', c.script].filter(Boolean).join(' ');
    case 'node': return `node ${c.program ?? ''}`;
    case 'python': return c.module ? `python -m ${c.module}` : `python ${c.program ?? ''}`;
    case 'go': return `go ${c.command || 'run'} ${c.package || '.'}`;
    case 'cargo': return ['cargo', c.command ?? 'run', c.package && `-p ${c.package}`, c.bin && `--bin ${c.bin}`].filter(Boolean).join(' ');
    case 'shell': return (c.command ?? '').split('\n')[0];
    case 'compound': return (c.configurations ?? []).join(' + ');
    default: return declaredSummary(c);
  }
}

/** 清单里的一行说明：`${栏}`、`${栏:缺省}`。路径去掉工作目录那一段。 */
function declaredSummary(c: Omit<RunConfig, 'id'>): string {
  const own = `${c.cwd ?? ''}/`;
  const value = (k: string) => (typeof c[k] === 'string' ? (own !== '/' && c[k].startsWith(own) ? c[k].slice(own.length) : c[k]) : '');
  return (declaredRun(c.type)?.summary ?? '').replace(/\$\{(\w+)(?::([^}]*))?\}/g, (_, k: string, usual?: string) => value(k) || usual || '').trim();
}

export function duration(ms: number): string {
  const s = Math.max(0, ms / 1000);
  if (s < 10) return tr(`${s.toFixed(1)} s`, `${s.toFixed(1)} 秒`);
  if (s < 60) return tr(`${Math.floor(s)} s`, `${Math.floor(s)} 秒`);
  const m = Math.floor(s / 60);
  if (m < 60) return tr(`${m} min`, `${m} 分钟`);
  return tr(`${Math.floor(m / 60)} h ${m % 60} min`, `${Math.floor(m / 60)} 小时 ${m % 60} 分`);
}

export function phaseText(s: RunSession): string {
  switch (s.phase) {
    case 'preparing': return s.config.type === 'java' ? tr('Compiling and resolving dependencies…', '正在编译、准备依赖…') : tr('Preparing…', '准备中…');
    case 'running': return s.port || declaredRun(s.config.type)?.ready ? tr('Starting…', '启动中…') : tr('Running', '运行中');
    case 'ready': return tr('Ready', '就绪');
    case 'stopping': return tr('Stopping…', '正在停止…');
    default: return s.error ? tr('Failed to start', '启动失败') : s.exitCode === null ? tr('Stopped', '已停止') : s.exitCode === 0 ? tr('Finished', '已结束') : tr(`Exited with code ${s.exitCode}`, `已退出，代码 ${s.exitCode}`);
  }
}

export const failed = (s: RunSession) => s.phase === 'exited' && (!!s.error || (s.exitCode ?? 0) !== 0);
export const stateIcon = (s: RunSession | undefined) => (!s ? 'stateIdle' : s.phase === 'ready' ? 'stateReady' : s.phase === 'exited' ? (failed(s) ? 'stateFailed' : 'stateIdle') : 'stateRunning');

export function runError(e: { code: string; message: string; details?: any }): string {
  const d = e.details ?? {};
  switch (e.code) {
    case 'sdkMissing': return d.spec ? tr(`${kindTitle(d.kind)} ${d.spec} is not installed (required by ${d.origin === 'config' ? 'this configuration' : d.origin})`, `没有安装 ${kindTitle(d.kind)} ${d.spec}（${d.origin === 'config' ? '此配置' : d.origin === 'project' ? '项目设置' : d.origin} 要求）`) : tr(`${kindTitle(d.kind)} was not found on this computer`, `本机没有找到 ${kindTitle(d.kind)}`);
    case 'programNotFound': return tr(`Program not found: ${d.program}`, `找不到程序：${d.program}`);
    case 'startFailed': return tr(`Cannot start the program: ${e.message}`, `无法启动程序：${e.message}`);
    case 'noDirectory': return tr(`Working directory does not exist: ${displayPath(d.path ?? '')}`, `工作目录不存在：${displayPath(d.path ?? '')}`);
    case 'envFile': return tr(`Cannot read the environment file: ${displayPath(d.path ?? '')}`, `无法读取环境变量文件：${displayPath(d.path ?? '')}`);
    case 'stepFailed': return d.code == null ? tr(`Could not run first: ${d.command}`, `前置任务没有成功：${d.command}`) : tr(`Exited with code ${d.code}: ${d.command}`, `前置命令退出，代码 ${d.code}：${d.command}`);
    case 'noConfig': return tr(`Run configuration “${d.name}” does not exist`, `运行配置“${d.name}”不存在`);
    case 'cycle': return tr(`“${d.name}” refers to itself`, `“${d.name}”引用了自己`);
    case 'noModule': return tr(`Cannot find the module of ${d.mainClass ?? displayPath(d.path ?? '')}. Select it in the configuration`, `找不到 ${d.mainClass ?? displayPath(d.path ?? '')} 所在的模块，请在配置里指定`);
    case 'noClasspath': return tr(`Cannot obtain the class path: ${e.message}`, `无法取得 classpath：${e.message}`);
    case 'noPackageJson': return tr(`package.json not found in ${displayPath(d.path ?? '')}`, `${displayPath(d.path ?? '')} 中没有 package.json`);
    case 'sourceLaunch': return tr(`Running a single source file requires JDK 11 or later (selected: ${d.version})`, `直接运行单个源文件需要 JDK 11 或更高版本（当前选用 ${d.version}）`);
    case 'unknownRunType': return tr(`This version of PeekIDE does not know the type “${d.type}”. It was probably written by a newer version`, `这个版本的 PeekIDE 不认识“${d.type}”类型，可能是更新的版本写下的`);
    case 'incomplete': return tr(`The configuration is incomplete: ${d.field}`, `配置不完整：缺少 ${d.field}`);
    default: return e.message;
  }
}

const program = (p: string) => p.split(/[\\/]/).pop() || p;
export const ownerText = (o: { pid: number; program: string } | null | undefined) => (o ? `${o.program ? program(o.program) : tr('Unknown process', '未知进程')} (PID ${o.pid})` : '');

/** 端口被占用时的三种选择：结束占用者、照样启动、取消。 */
export function portQuestion(d: { port: number; owner?: { pid: number; program: string } | null; name: string }, mayEnd = true): ConfirmOptions {
  const end = !!d.owner && mayEnd;
  const anyway = tr('Start Anyway', '仍然启动');
  return {
    title: tr(`Port ${d.port} Is Already in Use`, `端口 ${d.port} 已被占用`),
    message: d.owner ? tr(`“${d.name}” needs this port. It is held by:\n${ownerText(d.owner)}\n${d.owner.program}`, `“${d.name}”需要这个端口，目前占用它的是：\n${ownerText(d.owner)}\n${d.owner.program}`) : tr(`“${d.name}” needs this port, but another program is using it.`, `“${d.name}”需要这个端口，但有别的程序正在使用。`),
    type: 'warning',
    okText: end ? tr('End It and Start', '结束它并启动') : anyway,
    extra: end ? anyway : undefined,
  };
}

/** 应用自己写进控制台的说明；命令行原样显示。 */
export const noteText = (text: string) => tr(text, text.split('\n').map((l) => translateError(l) ?? l).join('\n'));
