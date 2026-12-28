/**
 * 页面由别的程序提供时（如 DSH 插件），那个程序在页面里写明接口在哪、哪些功能不提供：
 * `<meta name="slimstudio-host" content='{"base":"/prefix","platform":"linux","home":"/home/me","without":["desktop","terminal"]}'>`。
 * 接口与页面同源：`<base>/rpc`、`<base>/events`、`<base>/folders`。登录、来源与命令的检查由那个程序负责，
 * 这里的 without 只决定界面上显示什么。
 */
export interface HostPage {
  base: string;
  /** 服务器的系统，决定路径怎么写。 */
  platform: 'macos' | 'windows' | 'linux';
  /** 服务器上的家目录，用于把路径显示成 `~`。 */
  home?: string;
  /** features 下的目录名（terminal、http、lang、update），以及 mcp 和 desktop（窗口、外部程序等只有桌面上才有意义的）。 */
  without: readonly string[];
}

function read(): HostPage | null {
  const text = typeof document === 'undefined' ? null : document.querySelector('meta[name="slimstudio-host"]')?.getAttribute('content');
  if (!text) return null;
  const h = JSON.parse(text);
  return { base: String(h.base), platform: h.platform, home: h.home, without: Array.isArray(h.without) ? h.without : [] };
}

export const host = read();
export const without = (name: string) => !!host?.without.includes(name);
