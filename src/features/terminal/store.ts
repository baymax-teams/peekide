/** 打开着的终端标签。 */
import { create } from 'zustand';
import { rpc } from '@/api/client';
import type { TerminalShell } from '@/api/contract';
import { tr } from '@/i18n';
import { activateToolWindow } from '@/state/layout';
import { isSwitching, useProject } from '@/state/project';
import { panelId, viewModeOf } from '@/state/viewMode';
import { getSettings, setUiState } from '@/state/settings';
import { TerminalPane } from './pane';

export interface TerminalTab {
  key: string;
  title: string;
  pane: TerminalPane;
  ended: boolean;
}

export const useTerminals = create<{ tabs: TerminalTab[]; active: string | null; shells: TerminalShell[] | null; /** 递增以要求聚焦。 */ focus: number }>(() => ({ tabs: [], active: null, shells: null, focus: 0 }));

const SHELL = 'terminal.shell';
export const defaultShell = (shells: readonly TerminalShell[]) => shells.find((s) => s.id === getSettings().ui[SHELL]) ?? shells[0];
export const setDefaultShell = (id: string) => setUiState(SHELL, id);

export async function loadShells(): Promise<TerminalShell[]> {
  const known = useTerminals.getState().shells;
  if (known) return known;
  const shells = await rpc('terminal.shells', {});
  useTerminals.setState({ shells });
  return shells;
}

let seq = 0;
const closers = new Map<string, () => void>();

/** 移到另一个窗口的终端：程序还在后端跑着，接上去接着用。 */
interface Moved {
  id: string | null;
  title: string;
  cwd: string;
  shell?: string;
}
const moved = new Map<string, () => Moved>();
/** 这个窗口里已经接着的终端。 */
const attached = () => new Set([...moved.values()].map((m) => m().id));

export async function newTerminal(o: { cwd?: string; shell?: string; from?: Moved; /** 只加标签，不把窗口叫到前面。 */ quiet?: boolean } = {}) {
  const project = useProject.getState().project;
  if (!project) return;
  const shells = await loadShells().catch(() => []);
  if (useProject.getState().project?.id !== project.id || (o.from?.id && attached().has(o.from.id))) return;
  const shell = shells.find((s) => s.id === o.shell) ?? defaultShell(shells);
  const cwd = o.cwd ?? project.path;
  const key = `t${++seq}`;
  let id: string | null = o.from?.id ?? null;
  const pane = new TerminalPane(
    {
      open: async (cols, rows) => {
        // 换了窗口，大小也变了；程序会照新的重画。
        if (id) return void (await rpc('terminal.resize', { id, cols, rows }).catch(() => {}));
        const r = await rpc('terminal.open', { project: project.id, cwd, shell: shell?.id, cols, rows });
        id = r.id;
        // 打开期间标签可能已经关了。
        if (!useTerminals.getState().tabs.some((t) => t.key === key)) void rpc('terminal.close', { id }).catch(() => {});
      },
      read: (from) => rpc('terminal.read', { id: id!, from }),
      write: (data) => rpc('terminal.write', { id: id!, data }),
      resize: (cols, rows) => (id ? rpc('terminal.resize', { id, cols, rows }) : Promise.resolve()),
    },
    cwd,
  );
  const name = shell?.name ?? tr('Terminal', '终端');
  const { tabs } = useTerminals.getState();
  const used = new Set(tabs.map((t) => t.title));
  let title = o.from?.title ?? name;
  for (let i = 2; used.has(title); i++) title = `${o.from?.title ?? name} (${i})`;
  const started = Date.now();
  pane.onEnd = (code) => {
    // 正常退出就把标签收掉；出错或一闪而过时留着，让人看清楚发生了什么。
    if (code === 0 && Date.now() - started > 1500) return closeTerminal(key);
    pane.note(tr(`[Process ended${code === null ? '' : ` with code ${code}`}. Press Enter to close]`, `[进程已结束${code === null ? '' : `，代码 ${code}`}。按回车关闭]`));
    useTerminals.setState((s) => ({ tabs: s.tabs.map((t) => (t.key === key ? { ...t, ended: true } : t)) }));
  };
  pane.onDismiss = () => closeTerminal(key);
  closers.set(key, () => id && void rpc('terminal.close', { id }).catch(() => {}));
  moved.set(key, () => ({ id, title, cwd, shell: shell?.id }));
  useTerminals.setState((s) => ({ tabs: [...s.tabs, { key, title, pane, ended: false }], active: key, focus: s.focus + 1 }));
  if (!o.quiet) activateToolWindow('terminal');
}

/** 交出全部终端：这边只收掉标签，不结束里面的程序。已经结束的不带走。 */
export function giveTerminals() {
  const { tabs, active } = useTerminals.getState();
  if (!tabs.length) return null;
  const list = tabs.filter((t) => !t.ended).map((t) => ({ ...moved.get(t.key)!(), active: t.key === active }));
  useTerminals.setState({ tabs: [], active: null });
  for (const t of tabs) {
    closers.delete(t.key);
    moved.delete(t.key);
    t.pane.dispose();
  }
  return list;
}
export async function takeTerminals(list: (Moved & { active: boolean })[]) {
  // 正常情况下还没有别的标签；从主窗口新开了一个再叫过来时，接在后面。
  for (const t of list) await newTerminal({ cwd: t.cwd, shell: t.shell, from: t, quiet: true });
  const { tabs } = useTerminals.getState();
  const at = tabs.length - list.length + list.findIndex((t) => t.active);
  if (tabs[at]) useTerminals.setState((s) => ({ active: tabs[at].key, focus: s.focus + 1 }));
}

let first: Promise<void> | null = null;
/** 一个终端都没有时打开一个；同时多次调用只打开一次。 */
export function ensureTerminal(): Promise<void> {
  if (useTerminals.getState().tabs.length) return Promise.resolve();
  // 换走时留下的先接回来，没有才新建。
  first ??= reattach()
    .then(() => (useTerminals.getState().tabs.length ? undefined : newTerminal()))
    .finally(() => (first = null));
  return first;
}

/** 接上这个项目还开着的终端。 */
async function reattach() {
  const project = useProject.getState().project;
  // 终端在独立窗口里时由那个窗口来接。
  if (!project || (panelId ? panelId !== 'terminal' : viewModeOf('terminal') === 'window')) return;
  const list = await rpc('terminal.list', { project: project.id }).catch(() => []);
  if (useProject.getState().project?.id !== project.id) return;
  for (const t of list) await newTerminal({ from: { id: t.id, title: t.name, cwd: t.cwd, shell: t.shell }, quiet: true });
}

export function closeTerminal(key: string) {
  const s = useTerminals.getState();
  const i = s.tabs.findIndex((t) => t.key === key);
  if (i < 0) return;
  const tabs = s.tabs.filter((t) => t.key !== key);
  useTerminals.setState({ tabs, active: s.active === key ? (tabs[Math.min(i, tabs.length - 1)]?.key ?? null) : s.active, focus: s.focus + 1 });
  const { pane } = s.tabs[i];
  closers.get(key)?.();
  closers.delete(key);
  moved.delete(key);
  pane.dispose();
}

export function initTerminals() {
  let last = useProject.getState().project?.id;
  useProject.subscribe((s) => {
    if (s.project?.id === last) return;
    last = s.project?.id;
    if (isSwitching()) giveTerminals();
    else for (const t of useTerminals.getState().tabs) closeTerminal(t.key);
    if (s.project) void reattach();
  });
}
