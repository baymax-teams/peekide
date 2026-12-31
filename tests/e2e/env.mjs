// 启动一套隔离环境：演示仓库 + devserver（真实 Rust 后端）+ vite。
// 用法：node tests/e2e/env.mjs [--dir <目录>] [--port <vite 端口>] [--dev <后端端口>] [--project shop-app|.] [--vite <已运行的地址>] [--no-build]
// 打印一行 JSON（含 url），按 Ctrl+C 结束。也可以 import { startEnv } 在脚本里使用。
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createFixture, isolatedGitEnv } from './fixture.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

/** Chrome 不肯打开的端口（ERR_UNSAFE_PORT），只列系统可能分到的。 */
const UNSAFE = new Set([1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080]);
const anyPort = () =>
  new Promise((res, rej) => {
    const s = net.createServer();
    s.once('error', rej);
    s.listen(0, '127.0.0.1', () => {
      const { port } = s.address();
      s.close(() => res(port));
    });
  });
const freePort = async () => {
  for (;;) {
    const port = await anyPort();
    if (!UNSAFE.has(port)) return port;
  }
};

export async function startEnv(opts = {}) {
  const dir = fs.realpathSync(opts.dir ? (fs.mkdirSync(opts.dir, { recursive: true }), opts.dir) : fs.mkdtempSync(path.join(os.tmpdir(), 'peekide-e2e-')));
  const demo = path.join(dir, 'demo');
  if (!fs.existsSync(demo)) createFixture(demo);
  const token = 'dev';
  // 用例共用一个项目，上一个用例开着的文件不能带到下一个；要测恢复的用例自己打开。
  const settings = path.join(dir, 'data', 'settings.json');
  if (!fs.existsSync(settings)) {
    fs.mkdirSync(path.dirname(settings), { recursive: true });
    fs.writeFileSync(settings, JSON.stringify({ appearance: { restoreTabs: false } }));
  }
  const target = process.env.CARGO_TARGET_DIR ?? path.join(ROOT, 'target');
  const exe = path.join(target, 'debug', process.platform === 'win32' ? 'peekide-devserver.exe' : 'peekide-devserver');
  if (!opts.noBuild) execFileSync('cargo', ['build', '-q', '-p', 'peekide-devserver'], { cwd: ROOT, stdio: 'inherit' });
  const procs = [];
  const stop = () => procs.forEach((p) => p.kill());
  const run = (cmd, args, extra, ready) =>
    new Promise((resolve, reject) => {
      const p = spawn(cmd, args, { cwd: ROOT, stdio: ['ignore', 'pipe', 'pipe'], ...extra });
      procs.push(p);
      let out = '';
      let up = false;
      const onData = (d) => {
        out += d;
        // 终端颜色会把地址与端口隔开。
        if (out.replace(/\x1b\[[0-9;]*m/g, '').includes(ready)) resolve((up = true));
      };
      p.stdout.on('data', onData);
      p.stderr.on('data', onData);
      p.once('exit', (c) => (up && stop(), reject(new Error(`${cmd} exited ${c}: ${out.slice(-2000)}`))));
    });
  /** 在空闲端口上启动。从挑好到用上之间，端口可能被同时运行的别的用例占走，这时另挑一个。 */
  const serve = async (fixed, start) => {
    for (let left = fixed ? 0 : 5; ; left--) {
      const port = fixed ?? (await freePort());
      try {
        await start(port);
        return port;
      } catch (e) {
        if (left && /in use|only one usage|\b(48|98|10048)\b/i.test(e.message)) continue;
        // 没起来就把先起的也停掉，否则用例进程等着它们，永远不结束。
        stop();
        throw e;
      }
    }
  };
  const devPort = await serve(opts.dev, (port) => run(exe, [], { env: { ...isolatedGitEnv(demo), PEEKIDE_DEV_PORT: String(port), PEEKIDE_DEV_TOKEN: token, PEEKIDE_DATA_DIR: path.join(dir, 'data'), PEEKIDE_TRASH: path.join(dir, 'trash'), PEEKIDE_IDE_CONFIG: path.join(dir, 'ide'), /* 否则用例里启动的 node --test 以为自己是子测试 */ NODE_TEST_CONTEXT: undefined } }, 'peekide devserver'));
  // 可复用已在运行的 vite（--vite 或 PEEKIDE_VITE），多套环境并行时各自只起后端。
  const shared = opts.vite ?? process.env.PEEKIDE_VITE;
  // 几个用例文件同时运行时各起一个，不受“每个项目只许一个”的限制。
  const vitePort = shared ? null : await serve(opts.port, (port) => run(process.execPath, [path.join(ROOT, 'node_modules/vite/bin/vite.js'), '--port', String(port), '--strictPort', '--bypass-lock'], {}, `:${port}`));
  const project = opts.project === undefined ? path.join(demo, 'shop-app') : opts.project ? path.join(demo, opts.project) : null;
  const q = new URLSearchParams({ dev: String(devPort), token });
  if (project) q.set('project', project);
  const rpc = async (cmd, args = {}) => {
    const r = await (await fetch(`http://127.0.0.1:${devPort}/rpc`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-token': token }, body: JSON.stringify({ cmd, args }) })).json();
    if (r.err) throw Object.assign(new Error(r.err.message), r.err);
    return r.ok;
  };
  /** 用例自行写入会执行命令的配置后，预先确认信任，免得页面停在询问对话框。 */
  const trust = async (path) => {
    try {
      const p = await rpc('project.open', { path });
      await rpc('project.close', { project: p.id });
    } catch (e) {
      if (e.code !== 'untrustedConfig') throw e;
      await rpc('project.trustConfig', { repositories: e.details.repositories.map(({ root, fingerprint }) => ({ root, fingerprint })) });
    }
  };
  const git = (cwd, ...args) => execFileSync('git', args, { cwd: path.join(demo, cwd), env: isolatedGitEnv(demo) }).toString().trimEnd();
  return { dir, demo, url: `${shared ?? `http://127.0.0.1:${vitePort}`}/?${q}`, rpc, trust, git, stop };
}

/**
 * 删掉用例的目录。刚结束的进程在 Windows 上可能还占着它；fs.rmSync 自带的重试不管目录被占用的情况。
 * 十秒还放不开就是有进程没退，要报错。
 */
export function remove(dir) {
  const end = Date.now() + 10_000;
  for (;;) {
    try {
      return fs.rmSync(dir, { recursive: true, force: true });
    } catch (e) {
      if (Date.now() > end || !['EBUSY', 'EPERM', 'ENOTEMPTY'].includes(e.code)) throw e;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);
    }
  }
}

/** 用例失败时页面是什么样子，附在错误后面：偶发的失败往往只有这一次机会看清。 */
export async function explain(error, page) {
  const read = page.evaluate(() => {
    const text = (e, n = 160) => (e.textContent ?? '').replace(/\s+/g, ' ').trim().slice(0, n);
    const all = (s) => [...document.querySelectorAll(s)].map((e) => text(e));
    const a = document.activeElement;
    return {
      age: Math.round(performance.now()),
      focus: a && `${a.tagName}.${a.getAttribute('class') ?? ''} in ${a.closest('[role=dialog],[role=alertdialog]') ? 'dialog' : (a.closest('[data-tool-window]')?.dataset.toolWindow ?? 'page')}`,
      tabs: all('[data-editor-area] [role=tab]'),
      dialogs: all('[role=dialog],[role=alertdialog]'),
      menus: all('[role=menu]'),
      notifications: all('.noti-balloon'),
    };
  });
  read.catch(() => {});
  const hung = new Promise((r) => setTimeout(r, 3000, 'page does not respond').unref());
  const state = await Promise.race([read, hung]).then((s) => JSON.stringify(s, null, 1), String);
  const stack = error.stack;
  error.message += `\n${state}`;
  // spec 报告打印的是 stack，它在创建时就定下了。
  error.stack = `${stack}\n${state}`;
}

const PROFILES = path.join(ROOT, 'target', 'e2e-profiles');
/**
 * 启动 Chromium。各用例、脚本都从这里启动，不要直接用 chromium.launch。
 *
 * 完整版 Chrome 第一次使用一个新的用户目录时，会用空密码试登录一次 Windows，记一次失败。
 * 每个用例文件都是新目录，连着跑就会把用户的 Windows 账号锁住。先写好 Local State，
 * 让它以为已经查过，且密码从那以后（2100 年）没有变过。
 */
/** scrollbars：显示系统滚动条。自动化的浏览器默认藏起来，滚动条多一条少一条都看不出。 */
export async function launchChromium({ scrollbars = false } = {}) {
  const { chromium } = await import('@playwright/test');
  const executablePath = browserExecutable();
  const ignoreDefaultArgs = scrollbars ? ['--hide-scrollbars'] : undefined;
  if (process.platform !== 'win32') return chromium.launch({ executablePath, ignoreDefaultArgs });
  fs.mkdirSync(PROFILES, { recursive: true });
  // 上次被强行中断时留下的。
  for (const d of fs.readdirSync(PROFILES)) {
    const old = path.join(PROFILES, d);
    try {
      if (Date.now() - fs.statSync(old).mtimeMs > 3 * 3600_000) fs.rmSync(old, { recursive: true, force: true });
    } catch {}
  }
  const dir = fs.mkdtempSync(path.join(PROFILES, 'p-'));
  fs.writeFileSync(path.join(dir, 'Local State'), '{"password_manager":{"os_password_blank":false,"os_password_last_changed":"15746918400000000"}}');
  const browser = (await chromium.launchPersistentContext(dir, { executablePath, ignoreDefaultArgs })).browser();
  const close = browser.close.bind(browser);
  browser.close = async (...a) => {
    await close(...a);
    remove(dir);
  };
  return browser;
}

/** 使用本机已缓存的 Chromium，避免重新下载浏览器。 */
export function browserExecutable() {
  if (process.env.PW_EXE) return process.env.PW_EXE;
  const base = { darwin: path.join(os.homedir(), 'Library/Caches/ms-playwright'), win32: path.join(os.homedir(), 'AppData/Local/ms-playwright'), linux: path.join(os.homedir(), '.cache/ms-playwright') }[process.platform];
  if (!base || !fs.existsSync(base)) return undefined;
  for (const d of fs.readdirSync(base).filter((d) => d.startsWith('chromium_headless_shell-')).sort().reverse()) {
    for (const sub of fs.readdirSync(path.join(base, d))) {
      for (const n of ['chrome-headless-shell', 'headless_shell', 'chrome-headless-shell.exe']) {
        const f = path.join(base, d, sub, n);
        if (fs.existsSync(f)) return f;
      }
    }
  }
  return undefined;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const arg = (n) => {
    const i = process.argv.indexOf(`--${n}`);
    return i > 0 ? process.argv[i + 1] : undefined;
  };
  const env = await startEnv({ dir: arg('dir'), port: arg('port') && Number(arg('port')), dev: arg('dev') && Number(arg('dev')), project: arg('project'), vite: arg('vite'), noBuild: process.argv.includes('--no-build') });
  console.log(JSON.stringify({ url: env.url, demo: env.demo }));
  for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => (env.stop(), process.exit(0)));
}
