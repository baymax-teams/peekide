import { afterEach, expect, it, vi } from 'vitest';

const MAC = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)';
const WINDOWS = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)';

/** 在这种浏览器里打开由那种服务器提供的页面。 */
async function on(browser: string, server?: string) {
  vi.resetModules();
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(browser);
  document.head.innerHTML = server ? `<meta name="peekide-host" content='{"base":"/x","platform":"${server}","without":[]}'>` : '';
  return import('./platform');
}
afterEach(() => {
  document.head.innerHTML = '';
  vi.restoreAllMocks();
});

it('快捷键看浏览器，路径与文件名看项目所在的系统', async () => {
  expect(await on(MAC, 'windows')).toMatchObject({ isMac: true, isWindows: true, ignoresCase: true, projectPlatform: 'windows' });
  expect(await on(MAC, 'linux')).toMatchObject({ isMac: true, isWindows: false, ignoresCase: false });
  expect(await on(WINDOWS, 'macos')).toMatchObject({ isMac: false, isWindows: false, ignoresCase: true });
  expect(await on(MAC)).toMatchObject({ isMac: true, isWindows: false, ignoresCase: true, projectPlatform: 'macos' });
});

it('主菜单只有桌面版的 Mac 由系统提供', async () => {
  expect((await on(MAC)).hasSystemMenu).toBe(true);
  expect((await on(MAC, 'linux')).hasSystemMenu).toBe(false);
  expect((await on(WINDOWS)).hasSystemMenu).toBe(false);
});

it('下载 Git 的链接给的是服务器那种系统的', async () => {
  await on(MAC, 'windows');
  const openExternal = vi.fn();
  vi.doMock('@/ui', () => ({ openExternal }));
  const { gitProblem } = await import('./app/gitCheck');
  await gitProblem({ path: 'git', version: '2.10.0', ok: false, tooOld: true })!.actions![0].run();
  vi.doUnmock('@/ui');
  expect(openExternal).toHaveBeenCalledWith('https://git-scm.com/downloads/win');
});
