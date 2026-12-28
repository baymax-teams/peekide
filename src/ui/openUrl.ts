import { isTauri } from '@/api/client';
import { host } from '@/host';
import { tr } from '@/i18n';
import { notify } from '@/state/notifications';

let told = false;

/** 程序跑在服务器上，它说的 localhost 是那台服务器，不是看网页的这台电脑。 */
export function onHost(url: string, name = window.location.hostname): string {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    return url;
  }
  if (!/^(localhost|127(\.\d+){3}|0\.0\.0\.0|\[::1?\])$/i.test(u.hostname)) return url;
  u.hostname = name;
  return u.href;
}

/** 在系统浏览器打开网址；只允许 http(s) 与 mailto，避免仓库内容里的任意协议被执行。 */
export async function openExternal(url: string): Promise<void> {
  if (!/^(https?:|mailto:)/i.test(url)) return;
  if (host && onHost(url) !== url) {
    url = onHost(url);
    // 服务只监听本机时，换了地址也打不开；网页无从得知，只能先说明一次。
    if (!told) notify({ key: 'localhost', content: tr(`“localhost” is the server, so ${new URL(url).host} is opened instead. If it does not open, the program listens only on the server itself: let it listen on 0.0.0.0`, `程序在服务器上运行，已改为打开 ${new URL(url).host}。打不开时，说明程序只监听服务器本机，请让它监听 0.0.0.0`) });
    told = true;
  }
  if (isTauri) {
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    await openUrl(url);
  } else {
    window.open(url, '_blank', 'noopener');
  }
}
