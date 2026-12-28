/** 开发模式启动桌面应用。端口从 1420 起找没被占用的，几个项目可以同时开。多余的参数交给 tauri dev。 */
import { spawn } from 'node:child_process';
import net from 'node:net';
import { createRequire } from 'node:module';

/** 能监听、而且没有别的程序在应答：Windows 上别人占着 0.0.0.0 时，127.0.0.1 仍可能监听成功。 */
const free = async (port) => {
  const listens = await new Promise((ok) => { const s = net.createServer().once('error', () => ok(false)).listen(port, '127.0.0.1', () => s.close(() => ok(true))); });
  return listens && !(await new Promise((ok) => { const c = net.connect(port, '127.0.0.1').once('connect', () => (c.destroy(), ok(true))).once('error', () => ok(false)); }));
};
let port = +(process.env.SLIMSTUDIO_VITE_PORT ?? 1420);
while (!(await free(port))) port++;
const config = { build: { devUrl: `http://localhost:${port}`, beforeDevCommand: `npm run dev -- --port ${port}` } };
spawn(process.execPath, [createRequire(import.meta.url).resolve('@tauri-apps/cli/tauri.js'), 'dev', '--config', JSON.stringify(config), ...process.argv.slice(2)], { stdio: 'inherit' }).on('exit', (code) => process.exit(code ?? 1));
