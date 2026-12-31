/** 运行配置与会话的前端镜像，以及启动、停止时需要用户决定的几种情况。 */
import { create } from 'zustand';
import { on, rpc, toRpcError } from '@/api/client';
import type { RunConfig, RunItem, RunSession, RunSuggestion } from '@/api/contract';
import { refreshWindows, useAppWindows } from '@/app/window';
import { saveAllDocuments } from '@/features/history/fileDocument';
import { without } from '@/host';
import { tr } from '@/i18n';
import { languages } from '@/state/languages';
import { activateToolWindow, useLayout } from '@/state/layout';
import { beforeLeave } from '@/state/leave';
import type { LeaveKind } from '@/state/leave';
import { notify, notifyError } from '@/state/notifications';
import { keepStore, useProject } from '@/state/project';
import { panelId } from '@/state/viewMode';
import { getSettings, setUiState } from '@/state/settings';
import { confirm, openExternal } from '@/ui';
import type { ConfirmOptions } from '@/ui';
import { askChoice, confirmSdk } from './choices';
import { confirmTrust } from './TrustDialog';
import { portQuestion } from './text';

export type StartOptions = { debug?: boolean; ignorePort?: boolean; install?: boolean; ignoreDependencies?: boolean; installDebugger?: boolean };
/** 已保存的配置用 id，否则直接给出内容；keep 时启动后留下一份临时配置并选中它。 */
export type Target = { id: string } | { config: Omit<RunConfig, 'id'>; keep?: boolean };

interface State {
  project: string | null;
  configs: RunItem[];
  problems: string[];
  sessions: RunSession[];
  /** 自动发现的；null 为还没找过。 */
  suggestions: RunSuggestion[] | null;
  /** 运行窗口中选中的配置（configId）。 */
  selected: string | null;
}

const EMPTY: State = { project: null, configs: [], problems: [], sessions: [], suggestions: null, selected: null };
export const useRuns = create<State>(() => EMPTY);
keepStore(useRuns);

export const isLive = (s: RunSession) => s.phase !== 'exited';
/** 调试的归“调试”窗口，与“运行”互不相干。 */
export const isRun = (s: RunSession) => !s.debug;
export const windowOf = (s: Pick<RunSession, 'debug'>) => (s.debug ? 'debug' : 'run');
export const sessionOf = (sessions: readonly RunSession[], configId: string) => sessions.find((s) => s.configId === configId && isLive(s)) ?? sessions.find((s) => s.configId === configId);

// ── 主工具栏选中的配置，按项目记住 ──

const chosenKey = (path: string) => `run.chosen:${path}`;
export function chosenConfig(): RunItem | undefined {
  const p = useProject.getState().project;
  const { configs } = useRuns.getState();
  const name = p && (getSettings().ui[chosenKey(p.path)] as string | undefined);
  return configs.find((c) => c.name === name) ?? configs[0];
}
export function chooseConfig(c: Pick<RunItem, 'name'>) {
  const p = useProject.getState().project;
  if (p) setUiState(chosenKey(p.path), c.name);
}
export const chosenName = (ui: Record<string, any>, path: string | undefined) => (path ? (ui[chosenKey(path)] as string | undefined) : undefined);

// ── 载入 ──

let turn = 0;
/** 收到过几次会话变化。 */
let heard = 0;
export async function reloadRuns() {
  const project = useProject.getState().project?.id;
  if (!project) return useRuns.setState(EMPTY);
  const [mine, before] = [++turn, heard];
  try {
    const r = await rpc('run.list', { project });
    if (mine !== turn || useProject.getState().project?.id !== project) return;
    useRuns.setState((s) => {
      if (s.project !== project) return { ...EMPTY, project, ...r };
      // 等回答的时候又有程序启动或结束了，通知里的更新：不能让这份旧的盖回去，一闪而过的程序会永远显示成在运行。
      return heard === before ? { ...s, ...r } : { ...s, ...r, sessions: s.sessions };
    });
  } catch (e) {
    if (useProject.getState().project?.id === project) notifyError(tr('Cannot Read Run Configurations', '无法读取运行配置'), e);
  }
}

/** 这个项目里已经有的、建议过的类型。 */
export const usedTypes = () => {
  const { configs, suggestions } = useRuns.getState();
  return [...configs, ...(suggestions ?? [])].map((c) => c.type);
};

export async function discover() {
  const project = useProject.getState().project?.id;
  if (!project) return;
  try {
    const suggestions = await rpc('run.discover', { project });
    if (useProject.getState().project?.id === project) useRuns.setState({ suggestions });
  } catch {
    useRuns.setState({ suggestions: [] });
  }
}

const opened = new Set<string>();

/** 会话状态变化：就绪时打开网页；没在看运行窗口时，出错要说一声。 */
function announce(before: readonly RunSession[], after: readonly RunSession[]) {
  for (const s of after) {
    const old = before.find((x) => x.id === s.id);
    if (s.phase === 'ready' && s.config.openUrl && s.url && old && old.phase !== 'ready' && !opened.has(s.id)) {
      opened.add(s.id);
      void openExternal(s.url);
    }
    const failed = s.phase === 'exited' && old && old.phase !== 'exited' && old.phase !== 'stopping' && (s.error || (s.exitCode ?? 0) !== 0);
    if (failed && !useLayout.getState().visible[windowOf(s)])
      notify({ type: 'error', key: `run:${s.configId}`, title: tr(`“${s.name}” stopped unexpectedly`, `“${s.name}”意外停止`), actions: [{ text: tr('Show Output', '查看输出'), run: () => showSession(s) }] });
  }
}

export function showSession(s: Pick<RunSession, 'configId' | 'debug'>) {
  if (!s.debug) useRuns.setState({ selected: s.configId });
  activateToolWindow(windowOf(s));
}

// ── 启动与停止 ──

/** 调试器不随应用自带，第一次用到时说明是什么、多大、放在哪里。 */
function debuggerQuestion(d: Record<string, any>): ConfirmOptions {
  const text: Record<string, [string, string, string]> = {
    debugpy: [
      'Python',
      `Debugging “${d.name}” needs debugpy, Microsoft's debugger for Python (about 20 MB). It is downloaded with your own pip into the application's folder; the project's environment is not changed:`,
      `调试“${d.name}”需要 debugpy，微软官方的 Python 调试器，约 20 MB。会用你自己的 pip 下载到本应用的目录，不改动项目的环境：`,
    ],
    delve: [
      'Go',
      `Debugging “${d.name}” needs Delve, the debugger recommended by the Go project (about 20 MB). It is built with your own Go into the application's folder, which takes a minute or two; the project is not changed:`,
      `调试“${d.name}”需要 Delve，Go 官方推荐的调试器，约 20 MB。会用你自己的 Go 编译到本应用的目录，大约要一两分钟，不改动项目：`,
    ],
    codelldb: [
      'Rust',
      `Debugging “${d.name}” needs CodeLLDB, an open-source debugger built on LLDB (about 50 MB to download, 150 MB on disk). It is downloaded from its GitHub releases, which can take a few minutes, then verified and kept in the application's folder:`,
      `调试“${d.name}”需要 CodeLLDB，基于 LLDB 的开源调试器，下载约 50 MB，解开后约 150 MB。会从它的 GitHub 发布页下载，网络慢时要几分钟，核对校验和后放到本应用的目录：`,
    ],
  };
  const [language, en, zh] = text[d.kind] ?? text.debugpy;
  return { title: tr(`Download the ${language} Debugger?`, `下载 ${language} 调试器？`), message: `${tr(en, zh)}\n\n${d.path}`, okText: tr('Download and Debug', '下载并调试') };
}

/** 启动；需要用户决定时先问，再带着答案重试。返回是否真的启动了。 */
export async function start(target: Target, options: StartOptions = {}): Promise<boolean> {
  const project = useProject.getState().project?.id;
  if (!project) return false;
  await saveAllDocuments();
  const args = 'id' in target ? { id: target.id } : { config: { ...target.config, id: '' } as RunConfig, keep: target.keep };
  for (;;) {
    try {
      const { sessions } = await rpc('run.start', { project, ...args, options });
      await reloadRuns();
      const first = useRuns.getState().sessions.find((s) => sessions.includes(s.id));
      if (first) {
        if (isRun(first)) useRuns.setState({ selected: first.configId });
        const kept = 'keep' in target && target.keep && useRuns.getState().configs.find((c) => c.id === first.configId);
        if (kept) chooseConfig(kept);
        // 调试时看调试窗口；停下时它会自己打开。
        activateToolWindow(windowOf(first));
      }
      return true;
    } catch (e) {
      const err = toRpcError(e);
      const d = err.details ?? {};
      if (err.code === 'untrustedRun') {
        if (!(await confirmTrust(d.configs))) return false;
        await rpc('run.trust', { project, configs: d.configs });
      } else if (err.code === 'portBusy') {
        const may = !without('desktop');
        const r = await confirm(portQuestion(d, may));
        if (!r) return false;
        if (r === 'extra' || !may) options = { ...options, ignorePort: true };
        else if (d.owner) {
          try {
            await rpc('ports.kill', { port: d.port, pid: d.owner.pid });
          } catch (x) {
            notifyError(tr('Cannot End the Process', '无法结束进程'), x);
            return false;
          }
        }
      } else if (err.code === 'dependenciesMissing') {
        const r = await confirm({
          title: tr('Dependencies Are Not Installed', '依赖还没有安装'),
          message: tr(`“${d.name}” needs its dependencies first. This command will run in ${d.path}:\n\n${d.command}`, `运行“${d.name}”之前需要先安装依赖。将在 ${d.path} 执行：\n\n${d.command}`),
          okText: tr('Install and Run', '安装并运行'),
          extra: tr('Run Anyway', '直接运行'),
        });
        if (!r) return false;
        options = { ...options, ...(r === 'extra' ? { ignoreDependencies: true } : { install: true }) };
      } else if (err.code === 'languageOff') {
        const title = languages().find((l) => l.id === d.language)?.title ?? d.language;
        if (!(await confirm({ title: tr(`${title} Is Turned Off`, `${title} 已关闭`), message: tr(`“${d.name}” needs ${title}, which you turned off in Settings.`, `“${d.name}”要用到 ${title}，你在设置里把它关掉了。`), okText: tr('Turn On and Run', '打开并运行') }))) return false;
        await rpc('lang.turn', { language: d.language, on: true });
      } else if (err.code === 'untrustedSdk') {
        if (!(await confirmSdk(d as { kind: string; path: string }))) return false;
      } else if (err.code === 'choiceNeeded') {
        if (!(await askChoice(d.config, d.field))) return false;
      } else if (err.code === 'debuggerMissing') {
        const r = await confirm(debuggerQuestion(d));
        if (!r) return false;
        options = { ...options, installDebugger: true };
      } else {
        if (err.code === 'debugPortBusy' && d?.port === 5005) err.message = tr('Port 5005, which Gradle always uses for debugging, is already in use', 'Gradle 固定用 5005 端口调试，而它已被占用');
        notifyError(tr('Cannot Start', '无法启动'), err);
        return false;
      }
    }
  }
}

export const restart = (s: RunSession, options?: StartOptions) => {
  const saved = useRuns.getState().configs.some((c) => c.id === s.configId);
  return start(saved ? { id: s.configId } : { config: s.config }, options ?? { debug: s.debug });
};

/** 运行中的按钮，例如热重载：先把改动存下，否则用的是旧内容。 */
export async function control(s: RunSession, id: string) {
  await saveAllDocuments();
  await rpc('run.control', { session: s.id, id });
}

export async function stop(list: readonly RunSession[]) {
  await Promise.all(list.filter(isLive).map((s) => rpc('run.stop', { session: s.id }).catch(() => {})));
}

/** 用户保存过的就不再是临时配置。 */
export async function save({ temporary: _t, ...config }: RunConfig, shared: boolean): Promise<RunItem> {
  const project = useProject.getState().project!.id;
  const item = await rpc('run.save', { project, config: config as RunConfig, shared });
  await reloadRuns();
  return item;
}

/** 临时配置转为正式的。 */
export const keepConfig = ({ shared, ...c }: RunItem) => save(c as RunConfig, shared);

export async function remove(items: readonly RunItem[]) {
  const project = useProject.getState().project!.id;
  for (const i of items) await rpc('run.delete', { project, id: i.id });
  await reloadRuns();
}

/** 不在眼前的项目里还在跑的程序。只有退出应用才会结束它们，还有别的窗口时不必提。 */
async function runningElsewhere(): Promise<string[]> {
  await refreshWindows().catch(() => {});
  if (useAppWindows.getState().windows.length > 1) return [];
  const here = useProject.getState().project?.path;
  const all = await rpc('app.recent', {}).catch(() => []);
  return all.filter((r) => r.runs && r.path !== here).map((r) => tr(`${r.name}: ${r.runs} program(s)`, `${r.name}：${r.runs} 个程序`));
}

/** 设置 › 系统 › “关闭窗口时”。空为有程序在运行才问。 */
const ON_CLOSE = 'shell.closeWindow';

async function askLeave(kind: LeaveKind): Promise<boolean | (() => Promise<void>)> {
  // 换去别的项目：程序接着跑，标签和项目列表上有小圆点。
  if (kind === 'switch') return true;
  const live = useRuns.getState().sessions.filter(isLive);
  const names = [...live.map((s) => s.name), ...(kind === 'window' ? await runningElsewhere() : [])].join('\n');
  const policy = kind === 'window' ? getSettings().ui[ON_CLOSE] : '';
  if (!names) {
    const project = useProject.getState().project;
    if (policy !== 'always' || !project) return true;
    return !!(await confirm({
      title: tr('Close Window', '关闭窗口'),
      message: tr(`Close “${project.name}”?`, `要关闭“${project.name}”吗？`),
      okText: tr('Close', '关闭'),
      doNotAsk: { onRemember: () => setUiState(ON_CLOSE, '') },
    }));
  }
  const r = policy === 'stop' ? 'ok' : await confirm({
    title: tr('Programs Are Still Running', '还有程序在运行'),
    message: names,
    okText: kind === 'window' ? tr('Stop and Close', '停止并关闭') : tr('Stop and Continue', '停止并继续'),
    doNotAsk: kind === 'window' ? { onRemember: () => setUiState(ON_CLOSE, 'stop') } : undefined,
    // 关掉最后一个窗口会退出应用，程序也就没有了归属，因此只在切换项目时可以留着。
    extra: kind === 'project' ? tr('Keep Running', '保持运行') : undefined,
  });
  if (!r) return false;
  return r === 'extra' || stopAll;
}

async function stopAll() {
  const live = () => useRuns.getState().sessions.filter(isLive);
  const ended = async (ms: number) => {
    for (const end = Date.now() + ms; live().length && Date.now() < end; ) await new Promise((x) => setTimeout(x, 50));
  };
  await stop(live());
  await ended(5000);
  // 等不及优雅退出的强制结束。
  await Promise.all(live().map((s) => rpc('run.stop', { session: s.id, force: true }).catch(() => {})));
  await ended(3000);
}

export function initRuns() {
  on('run.changed', (e) => e.project === useProject.getState().project?.id && void reloadRuns());
  on('run.sessions', (e) => {
    const s = useRuns.getState();
    if (e.project !== s.project) return;
    heard++;
    useRuns.setState({ sessions: e.sessions });
    // 打开网页、报告意外停止由主窗口负责，否则会做两遍。
    if (!panelId) announce(s.sessions, e.sessions);
  });
  let last: string | undefined;
  const follow = () => {
    const id = useProject.getState().project?.id;
    if (id === last) return;
    last = id;
    useRuns.setState(EMPTY);
    void reloadRuns();
  };
  useProject.subscribe(follow);
  follow();
  beforeLeave(askLeave);
}
