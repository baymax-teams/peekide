/** 应用自身的更新：状态由外壳维护，各窗口只负责显示。浏览器开发模式没有更新。 */
import { create } from 'zustand';
import { isTauri, toRpcError } from '@/api/client';
import { useAppWindows } from '@/app/window';
import { lang, tr } from '@/i18n';
import { notify, removeNotification } from '@/state/notifications';
import { openDialog, useDialogs } from '@/state/dialogs';
import { getSettings, setUiState } from '@/state/settings';
import { openExternal } from '@/ui';

export interface Release {
  version: string;
  /** Markdown；用单独一行 `---` 隔开英文与中文。 */
  notes: string;
  date: string | null;
}

export type UpdateStatus =
  | { phase: 'idle' | 'checking' | 'upToDate' }
  | { phase: 'available' | 'ready'; release: Release }
  | { phase: 'downloading'; release: Release; received: number; total: number | null; waiting?: boolean }
  | { phase: 'failed'; message: string; release: Release | null; kept?: boolean };

export interface UpdateBackend {
  available: boolean;
  call: <T>(cmd: string) => Promise<T>;
  subscribe: (cb: (s: UpdateStatus) => void) => void;
}

const shell: UpdateBackend = {
  available: isTauri,
  call: async (cmd) => (await import('@tauri-apps/api/core')).invoke(cmd),
  subscribe: (cb) => void import('@tauri-apps/api/event').then(({ listen }) => listen<UpdateStatus>('update-changed', (e) => cb(e.payload))),
};
let backend = shell;
/** 测试用。 */
export const setUpdateBackend = (b: UpdateBackend) => void (backend = b);
export const canUpdate = () => backend.available;

export const RELEASES = 'https://github.com/baymax-teams/slimstudio/releases';
export const useUpdate = create<{ status: UpdateStatus }>(() => ({ status: { phase: 'idle' } }));

const KEY = 'app.update';
const SKIP = 'update.skip';
const FIRST = 8_000;
const EVERY = 6 * 3600_000;

export function notesFor(notes: string, language: string): string {
  const [en, zh] = notes.replace(/\r\n/g, '\n').split(/\n-{3,}\n/);
  return ((language === 'zh' && zh) || en).trim();
}

async function call(cmd: string): Promise<UpdateStatus | null> {
  try {
    return await backend.call<UpdateStatus | null>(cmd);
  } catch (e) {
    const status: UpdateStatus = { phase: 'failed', message: toRpcError(e).message, release: null };
    useUpdate.setState({ status });
    return status;
  }
}

export const download = () => call('update_download');
export const cancelDownload = () => call('update_cancel');
/** 关闭各窗口，然后安装并重新打开。任何一个窗口拒绝关闭都会中止，更新留到下次。 */
export const installAndRestart = () => call('update_install');
export const skip = (version: string) => void (setUiState(SKIP, version), removeNotification(KEY));

export async function showUpdate() {
  const { UpdateDialog } = await import('./UpdateDialog');
  if (!useDialogs.getState().stack.some((d) => d.component === UpdateDialog)) await openDialog(UpdateDialog, {});
}

/** 用户主动检查：无论结果如何都有回应。 */
export async function checkNow() {
  removeNotification(KEY);
  void showUpdate();
  await call('update_check');
}

/** 自动检查：没有新版本、断网时都不打扰。 */
export async function checkQuietly() {
  if (getSettings().ui['update.autoCheck'] === false) return;
  // 每个窗口都会走到这里，只由第一个窗口负责。
  const { windows } = useAppWindows.getState();
  if (windows.length && !windows[0].current) return;
  if (['checking', 'downloading', 'ready'].includes(useUpdate.getState().status.phase)) return;
  const s = await call('update_check');
  if (s?.phase === 'available' && getSettings().ui[SKIP] !== s.release.version) offer(s.release);
}

function offer(r: Release) {
  notify({
    key: KEY, title: tr(`SlimStudio ${r.version} is available`, `SlimStudio ${r.version} 可以更新了`),
    actions: [
      { text: tr('Update…', '更新…'), run: showUpdate },
      { text: tr('Skip This Version', '跳过此版本'), run: () => skip(r.version) },
    ],
  });
}

export function initUpdates() {
  if (!backend.available) return;
  let phase = '';
  backend.subscribe((status) => {
    useUpdate.setState({ status });
    // 下载期间关掉了对话框的，完成后提醒一次。
    if (status.phase === 'ready' && phase === 'downloading' && !useDialogs.getState().stack.length)
      notify({ key: KEY, sticky: true, title: tr(`SlimStudio ${status.release.version} is ready to install`, `SlimStudio ${status.release.version} 已下载好`), actions: [{ text: tr('Restart and Update', '重启并更新'), run: () => void installAndRestart() }] });
    phase = status.phase;
  });
  void call('update_status').then((s) => {
    if (!s) return;
    useUpdate.setState({ status: s });
    if (s.phase === 'failed') notify({ key: KEY, type: 'error', title: tr('Could not install the update', '更新没有装上'), content: s.message, actions: [{ text: tr('Download Page', '下载页面'), keepOpen: true, run: () => openExternal(RELEASES) }] });
  });
  setTimeout(() => void checkQuietly(), FIRST);
  setInterval(() => void checkQuietly(), EVERY);
}

export const currentNotes = (r: Release) => notesFor(r.notes, lang());
