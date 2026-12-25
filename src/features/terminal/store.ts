/** 打开着的终端标签。 */
import { create } from 'zustand';
import { rpc } from '@/api/client';
import type { TerminalShell } from '@/api/contract';
import { tr } from '@/i18n';
import { activateToolWindow } from '@/state/layout';
import { useProject } from '@/state/project';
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

export async function newTerminal(o: { cwd?: string; shell?: string } = {}) {
  const project = useProject.getState().project;
  if (!project) return;
  const shells = await loadShells().catch(() => []);
  const shell = shells.find((s) => s.id === o.shell) ?? defaultShell(shells);
  const cwd = o.cwd ?? project.path;
  const key = `t${++seq}`;
  let id: string | null = null;
  const pane = new TerminalPane(
    {
      open: async (cols, rows) => {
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
  let title = name;
  for (let i = 2; used.has(title); i++) title = `${name} (${i})`;
  const started = Date.now();
  pane.onEnd = (code) => {
    // 正常退出就把标签收掉；出错或一闪而过时留着，让人看清楚发生了什么。
    if (code === 0 && Date.now() - started > 1500) return closeTerminal(key);
    pane.note(tr(`[Process ended${code === null ? '' : ` with code ${code}`}. Press Enter to close]`, `[进程已结束${code === null ? '' : `，代码 ${code}`}。按回车关闭]`));
    useTerminals.setState((s) => ({ tabs: s.tabs.map((t) => (t.key === key ? { ...t, ended: true } : t)) }));
  };
  pane.onDismiss = () => closeTerminal(key);
  closers.set(key, () => id && void rpc('terminal.close', { id }).catch(() => {}));
  useTerminals.setState((s) => ({ tabs: [...s.tabs, { key, title, pane, ended: false }], active: key, focus: s.focus + 1 }));
  activateToolWindow('terminal');
}

let first: Promise<void> | null = null;
/** 一个终端都没有时打开一个；同时多次调用只打开一次。 */
export function ensureTerminal(): Promise<void> {
  if (useTerminals.getState().tabs.length) return Promise.resolve();
  first ??= newTerminal().finally(() => (first = null));
  return first;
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
  pane.dispose();
}

export function initTerminals() {
  let last = useProject.getState().project?.id;
  useProject.subscribe((s) => {
    if (s.project?.id === last) return;
    last = s.project?.id;
    for (const t of useTerminals.getState().tabs) closeTerminal(t.key);
  });
}
