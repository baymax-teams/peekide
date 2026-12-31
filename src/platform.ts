/** 平台判断与快捷键显示。快捷键统一用 `Mod+Shift+K` 描述：Mod 在 macOS 为 ⌘，在 Windows 为 Ctrl。 */
import { host } from './host';

export type Platform = 'macos' | 'windows' | 'linux';

function detect(): Platform {
  if (typeof navigator === 'undefined') return 'macos';
  const forced = new URLSearchParams(globalThis.location?.search ?? '').get('platform');
  if (forced === 'macos' || forced === 'windows' || forced === 'linux') return forced;
  const ua = navigator.userAgent;
  if (ua.includes('Windows')) return 'windows';
  if (ua.includes('Mac')) return 'macos';
  return 'linux';
}

export const platform: Platform = detect();
export const isMac = platform === 'macos';
/** 主菜单和窗口按钮由 macOS 提供。页面在 Mac 的浏览器里、由别的程序提供时没有这些，要和别的系统一样自己画菜单。 */
export const hasSystemMenu = isMac && !host;
/** 项目所在的系统，决定路径怎么写。页面由别的程序提供时，它是那台服务器的系统，与看网页的这台电脑无关。 */
export const projectPlatform: Platform = host?.platform ?? platform;
export const isWindows = projectPlatform === 'windows';
/** 项目所在的系统通常不区分文件名大小写。 */
export const ignoresCase = projectPlatform !== 'linux';
