/**
 * 页面由别的程序提供时（如 DSH 插件），那个程序在页面里写明接口在哪、哪些功能不提供：
 * `<meta name="peekide-host" content='{"base":"/prefix","platform":"linux","home":"/home/me","without":["desktop","terminal"]}'>`。
 * 接口与页面同源：`<base>/rpc`、`<base>/events`、`<base>/folders`。登录、来源与命令的检查由那个程序负责，
 * 这里的 without 只决定界面上显示什么。
 */
export interface HostPage {
  base: string;
  /** 那个程序的名字，用在“跟随 …”这类文案里。 */
  name?: string;
  /** 服务器的系统，决定路径怎么写。 */
  platform: 'macos' | 'windows' | 'linux';
  /** 服务器上的家目录，用于把路径显示成 `~`。 */
  home?: string;
  /** features 下的目录名（terminal、http、lang、update），以及 mcp、desktop（窗口、外部程序等只有桌面上才有意义的）、trust（这个人不能信任仓库自带的设置）。 */
  without: readonly string[];
}

function read(): HostPage | null {
  const text = typeof document === 'undefined' ? null : document.querySelector('meta[name="peekide-host"]')?.getAttribute('content');
  if (!text) return null;
  const h = JSON.parse(text);
  return { base: String(h.base), name: h.name, platform: h.platform, home: h.home, without: Array.isArray(h.without) ? h.without : [] };
}

export const host = read();
export const without = (name: string) => !!host?.without.includes(name);

/**
 * 那个程序可以把自己的深浅色与语言写在 `<html data-host-scheme="dark|light" data-host-lang="zh-CN">` 上，随时可以改。
 * 主题为“跟随”时 `<html>` 上会有 data-host-theme，它可以用自己的样式表给 tokens.css 里的变量换一套取值。
 */
const around = () => (host ? document.documentElement.dataset : {});
export const hostScheme = () => around().hostScheme as 'dark' | 'light' | undefined;
export const hostLang = () => around().hostLang || undefined;
export function onHostScheme(changed: () => void) {
  if (host) new MutationObserver(changed).observe(document.documentElement, { attributeFilter: ['data-host-scheme'] });
}

/** 那个程序里的一个 AI 对话。 */
export interface HostChat {
  id: string;
  title: string;
  /** 正在工作；这时发过去的内容会排队。 */
  busy?: boolean;
  /** 此刻在那个程序里打开着的。 */
  current?: boolean;
}
/** 那个程序另外能做的事。由它的脚本在页面启动之前放在 `window.peekideHost` 上，可以只给一部分。 */
export interface HostLink {
  /** 页面能打开文件之后登记：之前攒下的立刻交出来，以后有新的随时再交。path 为绝对路径，line 从 1 起，project 是要打开的项目。 */
  onOpen?(open: (file: HostFile) => void): void;
  /** 页面正在消失，它自己发出的请求会一起取消：最后这几个命令（没存的编辑、写了一半的提交说明）交给那个程序去送，送到为止。 */
  keep?(call: { cmd: string; args: unknown }): void;
  /** 能去的目录由那个程序授权时：请用户多放开几个。返回新放开的；取消时为空。 */
  grant?(): Promise<string[]>;
  /** 选目录时最上层叫什么；省略时是“工作区”。 */
  places?: string;
  /** 可以收下文字的 AI 对话。 */
  chats?: {
    /** 与这个项目目录有关的，当前的在前，其次是最近的。 */
    list(project: string): Promise<HostChat[]>;
    /** 省略 id 时新开一个对话。对方收下之后才返回。 */
    send(project: string, text: string, id?: string): Promise<HostChat>;
    show(id: string): void;
  };
}
export interface HostFile {
  project: string;
  /** 省略时只打开项目。 */
  path?: string;
  line?: number;
}
export const hostLink = (): HostLink => (host && (window as { peekideHost?: HostLink }).peekideHost) || {};
