/** 启动流程：设置 → 主题 → 状态订阅 → 功能登记 → 打开项目。 */
import { isTauri, on, rpc } from '@/api/client';
import { installKeymap, runAction } from '@/actions/registry';
import { host } from '@/host';
import { initConsole } from '@/features/console/store';
import { cancelInteractions, initInteractions } from '@/features/credentials/register';
import { loadFeatures } from '@/features';
import { initChanges } from '@/state/changes';
import { initLayout, useLayout } from '@/state/layout';
import { initExtensions, loadExtensions } from '@/state/extensions';
import { initProject } from '@/state/project';
import { flushUiState, getSettings, loadSettings } from '@/state/settings';
import { initTasks } from '@/state/tasks';
import { initTheme } from '@/theme/theme';
import { isModalOpen } from '@/ui';
import { registerAppActions } from './actions/app';
import { registerGitActions } from './actions/git';
import { initFolderDrop } from './dropFolder';
import { installDoubleShift } from './findAction';
import { installContextMenus } from './inputMenu';
import { initGitCheck } from './gitCheck';
import { initShortcuts } from './shortcuts';
import { initNativeMenu } from './nativeMenu';
import { setHome } from './paths';
import { panelId } from '@/state/viewMode';
import { initOutside, useLoose } from './loose';
import { initProjectTabs } from './projectTabs';
import { initTabs, keepParkedTabs } from './tabs';
import { closePanel, initPanels, panelReady } from './panelWindows';
import { LAST_PROJECT, closeAllParked, confirmLeave, mayCloseParked, openForPanel, openProjectPath, reloadRecent } from './projects';
import { initRootWatch } from './rootWatch';
import { initTrustWatch } from './repoTrust';
import { provideShellServices } from './services';
import { ConsoleTab, LogTab, registerGitToolWindows } from './shell/ToolWindows';
import { trackToolWindows } from './toolWindows';
import { blockBrowserKeys, initWindow, refreshWindows, logUncaught, mark, reportReady, useAppWindows } from './window';

let running: Promise<void> | null = null;

/** 只执行一次；失败后再次调用会重试。 */
export function bootstrap(): Promise<void> {
  running ??= start().catch((e) => {
    running = null;
    throw e;
  });
  return running;
}

/** 关闭窗口前：询问，再写出尚未落盘的界面状态。 */
async function beforeClose(): Promise<boolean> {
  if (panelId) return closePanel();
  // 先问完再动手：确认离开时当前项目的标签就关了，之后不能再有人说不。
  if (!(await mayCloseParked())) return false;
  if (!(await confirmLeave('window'))) return keepParkedTabs(), false;
  await closeAllParked();
  await flushUiState().catch(() => {});
  await refreshWindows();
  if (useAppWindows.getState().windows.length <= 1) cancelInteractions();
  return true;
}

async function start() {
  logUncaught();
  mark('script');
  await Promise.all([loadSettings(), loadExtensions()]);
  mark('settings');
  await loadFeatures();
  mark('features');
  initTheme();
  // 编辑器与提交图按字形尺寸排版，先等内置字体就绪；加载异常时不阻塞启动。
  await Promise.race([Promise.all(['13px "Inter Variable"', '13px "Geist Mono Variable"'].map((f) => document.fonts.load(f))).catch(() => {}), new Promise((r) => setTimeout(r, 1500))]);
  mark('fonts');
  if (host?.home) setHome(host.home);
  if (isTauri) await import('@tauri-apps/api/path').then(async (p) => setHome(await p.homeDir())).catch(() => {});
  // 以下都是同步登记，不会失败；可能失败的步骤必须放在前面，否则重试会重复登记。
  registerGitToolWindows();
  initProject();
  initExtensions();
  initChanges();
  initLayout();
  initTabs();
  initProjectTabs();
  initTasks();
  initConsole();
  initInteractions();
  provideShellServices();
  registerAppActions();
  registerGitActions();
  useLayout.setState((s) => ({
    gitTabs: [{ id: 'log', title: 'Log', component: LogTab, props: {}, closable: false }, { id: 'console', title: 'Console', component: ConsoleTab, props: {}, closable: false }, ...s.gitTabs.filter((t) => t.id !== 'log' && t.id !== 'console')],
    activeGitTab: s.activeGitTab ?? 'log',
  }));
  initShortcuts();
  installKeymap(isModalOpen);
  blockBrowserKeys();
  installDoubleShift();
  installContextMenus();
  if (host) on('server.missed', () => void runAction('app.reload'));
  trackToolWindows();
  initWindow(beforeClose);
  // 独立窗口里这些由主窗口负责。
  if (!panelId) {
    initFolderDrop();
    initRootWatch();
    initTrustWatch();
    initNativeMenu();
    void reloadRecent().catch(() => {});
  }
  // 打开失败会自行提示并停在欢迎页，不算启动失败。
  await initPanels().catch(() => {});
  if (panelId) {
    await openForPanel(new URLSearchParams(window.location.search).get('project')!);
    panelReady();
    return void reportReady();
  }
  if (useLoose.getState().on) void initOutside().catch(() => {});
  else {
    await openInitialProject().catch(() => {});
    void initOutside().catch(() => {});
    initGitCheck();
  }
  void reportReady();
}

async function openInitialProject() {
  const q = new URLSearchParams(window.location.search);
  const path = q.get('project');
  if (path) return void (await openProjectPath(path, 'this'));
  const s = getSettings();
  const last = s.ui[LAST_PROJECT] as string | undefined;
  if (q.has('welcome') || !last || !s.appearance.reopenLastProject) return;
  // 目录可能已被删除；恢复是便利功能，此时安静地停在欢迎页。
  const recent = await rpc('app.recent', {}).catch(() => []);
  if (recent.some((r) => r.path === last && r.exists)) await openProjectPath(last, 'this');
}
