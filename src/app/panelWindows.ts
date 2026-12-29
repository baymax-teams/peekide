/**
 * 工具窗口放进独立的系统窗口。
 *
 * 独立窗口是同一个应用的另一个页面，只显示一个工具窗口，数据照样向后端要；
 * 只在前端的状态（查找条件、终端标签）打开时交过去，关掉时交回来。
 * 打开文件、看差异这类要用编辑区的操作，转给主窗口做。
 */
import { create } from 'zustand';
import { isTauri } from '@/api/client';
import type { ProjectInfo } from '@/api/contract';
import { provide, services } from '@/services';
import type { Services } from '@/services';
import { activateToolWindow, setToolWindowVisible, useLayout } from '@/state/layout';
import type { ToolWindowId } from '@/state/layout';
import { useProject } from '@/state/project';
import { getSettings, setUiState } from '@/state/settings';
import { getToolWindow, isToolWindowAvailable } from '@/state/toolWindows';
import { panelId, viewModeOf, windowHost } from '@/state/viewMode';
import type { ViewMode } from '@/state/viewMode';
import { setViewMode } from './toolWindows';
import { focusWindow, refreshWindows, useAppWindows } from './window';

type Message =
  /** 独立窗口准备好了，来要状态。 */
  | { type: 'ready' }
  | { type: 'state'; state: unknown }
  /** 主窗口要求它交回状态并关掉。 */
  | { type: 'close' }
  /** 独立窗口关了；mode 为换成的模式，没有时只是关掉。 */
  | { type: 'closed'; mode?: ViewMode; state: unknown }
  | { type: 'focus' }
  | { type: 'activate'; id: ToolWindowId }
  | { type: 'service'; name: keyof Services; args: unknown[] };
type Envelope = Message & { project: string; panel: string; to: 'main' | 'panel' };

// ── 通道 ──

const CHANNEL = 'panel-message';
let post: (m: Envelope) => void = () => {};

async function connect(receive: (m: Envelope) => void) {
  if (isTauri) {
    const { emit, listen } = await import('@tauri-apps/api/event');
    await listen<Envelope>(CHANNEL, (e) => receive(e.payload));
    post = (m) => void emit(CHANNEL, m);
  } else if (typeof BroadcastChannel !== 'undefined') {
    const c = new BroadcastChannel(CHANNEL);
    c.onmessage = (e) => receive(e.data as Envelope);
    post = (m) => c.postMessage(m);
  }
}
function send(panel: string, to: Envelope['to'], m: Message) {
  const project = useProject.getState().project?.id;
  // 函数之类带不过去的直接丢掉。
  if (project) post(JSON.parse(JSON.stringify({ ...m, project, panel, to })));
}
const invoke = async (cmd: string, args: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke(cmd, args);

const boundsKey = (id: string) => `layout.window.${id}`;
const give = (id: string) => getToolWindow(id)?.detachable?.give?.() ?? null;
const take = async (id: string, state: unknown) => {
  if (state != null) await getToolWindow(id)?.detachable?.take?.(state);
};

// ── 主窗口这边 ──

/** 已经打开、还没来要状态的，先替它留着。 */
const waiting = new Map<string, unknown>();
/** 开着的独立窗口。 */
const opened = new Set<string>();
/** 正在收回的，收到内容后继续。 */
const recalled = new Map<string, () => void>();
/** 上次交过去的内容。没有变化就不再交，免得旧的盖掉那边后来的改动。 */
const given = new Map<string, string>();
const fresh = (id: string): unknown => {
  const state = give(id);
  const text = JSON.stringify(state);
  if (state == null || given.get(id) === text) return null;
  given.set(id, text);
  return state;
};

function open(id: string) {
  const project = useProject.getState().project;
  if (!project) return;
  given.delete(id);
  waiting.set(id, fresh(id));
  show(id, project);
}

/** 打开它的窗口；已经开着就叫到前面。窗口要是没打招呼就没了（崩溃），再点一次照样能开出来。 */
function show(id: string, project: ProjectInfo) {
  opened.add(id);
  const title = `${getToolWindow(id)?.title() ?? id} – ${project.name}`;
  if (isTauri) {
    void invoke('open_panel', { panel: id, project: { id: project.id, path: project.path, name: project.name }, title, bounds: getSettings().ui[boundsKey(id)] ?? null }).catch(() => {
      void take(id, waiting.get(id));
      setToolWindowVisible(id, false);
    });
    return;
  }
  const u = new URL(window.location.href);
  u.searchParams.delete('welcome');
  u.searchParams.set('project', project.path);
  u.searchParams.set('panel', id);
  window.open(u, `panel-${id}`, 'popup,width=900,height=560');
}

/** 在主窗口里执行独立窗口转来的操作。预览不抢走它的焦点。 */
async function serve(name: keyof Services, args: any[]) {
  (services[name] as (...a: unknown[]) => unknown)(...args);
  if (name === 'updateDiffPreview' || args[0]?.preview) return;
  await toFront();
}
async function toFront() {
  if (!isTauri) return window.focus();
  await refreshWindows();
  const me = useAppWindows.getState().windows.find((w) => w.current);
  if (me) await focusWindow(me.label);
}

async function inMain(m: Envelope) {
  const { panel: id } = m;
  if (m.type === 'ready') {
    send(id, 'panel', { type: 'state', state: waiting.get(id) ?? null });
    waiting.delete(id);
  } else if (m.type === 'closed') {
    opened.delete(id);
    const back = recalled.get(id);
    if (back) {
      await take(id, m.state).catch(() => {});
      // 浏览器不让页面自己开窗口，换回来时没法替用户打开，算作收起。
      if (!isTauri) setToolWindowVisible(id, false);
      return back();
    }
    // 模式已经在这边换掉的，状态收下即可。
    if (m.mode && viewModeOf(id) === 'window') {
      useLayout.setState((s) => ({ visible: { ...s.visible, [id]: false } }));
      // 状态接好了再显示：终端看到自己是空的会新开一个。
      await take(id, m.state).catch(() => {});
      setViewMode(id, m.mode);
      return toFront();
    }
    if (viewModeOf(id) === 'window') setToolWindowVisible(id, false);
    await take(id, m.state).catch(() => {});
  } else if (m.type === 'activate') {
    activateToolWindow(m.id);
    void toFront();
  } else if (m.type === 'service') void serve(m.name, m.args);
}

/** 这些操作针对某个工具窗口：它在独立窗口里时转过去。 */
const OWNED: Partial<Record<keyof Services, string>> = { openLogTab: 'git', showInLog: 'git', filterLogByBranch: 'git', openTerminal: 'terminal' };

function forwardOwned() {
  for (const [name, id] of Object.entries(OWNED) as [keyof Services, string][]) {
    const own = services[name] as (...a: any[]) => unknown;
    provide({
      [name]: (...args: unknown[]) => {
        if (viewModeOf(id) !== 'window' || !useLayout.getState().visible[id]) return own(...args);
        send(id, 'panel', { type: 'service', name, args });
        windowHost.focus(id);
      },
    });
  }
}

/** 换项目之前：把独立窗口里的终端、查找条件收回来，跟着项目留在后台；换回来时窗口再打开。 */
export async function recallPanels() {
  await Promise.all([...opened].map((id) => new Promise<void>((ok) => {
    recalled.set(id, ok);
    send(id, 'panel', { type: 'close' });
    // 窗口已经不在或没有回应。
    setTimeout(ok, 1000);
  })));
  opened.clear();
  recalled.clear();
}

/** 上次退出时开着的独立窗口照样打开。浏览器会拦下不是用户点出来的窗口，只在桌面端做。 */
export function restorePanels() {
  if (panelId || !isTauri) return;
  const { visible } = useLayout.getState();
  for (const id of Object.keys(visible)) if (visible[id] && viewModeOf(id) === 'window' && isToolWindowAvailable(id)) open(id);
}

// ── 独立窗口这边 ──

/** 要用编辑区或别的工具窗口的操作。 */
const TO_MAIN: (keyof Services)[] = [
  'openFile', 'openDiff', 'updateDiffPreview', 'openCommit', 'openLogTab', 'showInLog', 'filterLogByBranch', 'showCommitDiff', 'compareBranches', 'compareWithWorktree',
  'openFileHistory', 'openSelectionHistory', 'annotate', 'browseRevision', 'openTerminal', 'quickOpen', 'compareWithRevision', 'compareWithBranch',
];

/** 状态已经交接过来，可以显示内容了。终端看到自己是空的会新开一个，因此不能提前显示。 */
export const usePanelReady = create(() => false);

let leaving = false;
/** 交回状态；消息送出后才能关，否则就丢了。 */
async function handBack(mode?: ViewMode) {
  if (leaving) return;
  leaving = true;
  send(panelId!, 'main', { type: 'closed', mode, state: give(panelId!) });
  await new Promise((r) => setTimeout(r, 60));
}
async function leave(mode?: ViewMode) {
  await handBack(mode);
  if (isTauri) await (await import('@tauri-apps/api/window')).getCurrentWindow().destroy();
  else window.close();
}
/** 换成别的视图模式：回到主窗口。 */
export const returnToMain = (mode: ViewMode) => void (mode === 'window' || leave(mode));
/** 用户关掉独立窗口。 */
export const closePanel = async () => (await handBack(), true);

function inPanel(m: Envelope) {
  if (m.panel !== panelId) return;
  if (m.type === 'state') void take(panelId, m.state).catch(() => {}).then(() => usePanelReady.setState(true));
  else if (m.type === 'close') void leave();
  else if (m.type === 'service') (services[m.name] as (...a: unknown[]) => unknown)(...m.args);
  else if (m.type === 'focus') window.focus();
}

async function rememberBounds() {
  if (!isTauri) return;
  const w = (await import('@tauri-apps/api/window')).getCurrentWindow();
  let timer: ReturnType<typeof setTimeout>;
  const save = () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      if ((await w.isMaximized()) || (await w.isMinimized())) return;
      const scale = await w.scaleFactor();
      const [p, s] = [(await w.outerPosition()).toLogical(scale), (await w.innerSize()).toLogical(scale)];
      setUiState(boundsKey(panelId!), { x: Math.round(p.x), y: Math.round(p.y), w: Math.round(s.width), h: Math.round(s.height) });
    }, 400);
  };
  await w.onMoved(save);
  await w.onResized(save);
}

export async function initPanels() {
  await connect((m) => {
    if (m.project !== useProject.getState().project?.id || m.to !== (panelId ? 'panel' : 'main')) return;
    if (panelId) inPanel(m);
    else void inMain(m);
  });
  if (!panelId) {
    windowHost.open = open;
    windowHost.close = (id) => send(id, 'panel', { type: 'close' });
    windowHost.focus = (id) => {
      const state = fresh(id);
      // 主窗口里刚发起的（换了查找内容、新开了终端）一并交过去。
      if (state != null) send(id, 'panel', { type: 'state', state });
      const { project } = useProject.getState();
      if (isTauri) project && show(id, project);
      else send(id, 'panel', { type: 'focus' });
    };
    forwardOwned();
    return;
  }
  const me = panelId;
  windowHost.close = () => void leave();
  windowHost.activate = (id) => send(me, 'main', { type: 'activate', id });
  for (const name of TO_MAIN) if (OWNED[name] !== me) provide({ [name]: (...args: unknown[]) => (send(me, 'main', { type: 'service', name, args }), Promise.resolve()) });
  if (!isTauri) window.addEventListener('pagehide', () => void handBack());
  void rememberBounds();
}
/** 项目打开之后：告诉主窗口可以把状态交过来了。 */
export function panelReady() {
  send(panelId!, 'main', { type: 'ready' });
  // 主窗口没有回应也不能一直空着。
  setTimeout(() => usePanelReady.setState(true), 3000);
}
