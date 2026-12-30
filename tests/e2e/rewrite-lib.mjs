// 历史改写各测试文件共用的环境与操作。每个文件独立启动后端，可以并行。
// PEEKIDE_VITE 复用已运行的 vite，PEEKIDE_NO_BUILD 跳过后端构建，PEEKIDE_E2E_DIR 指定数据目录，
// PEEKIDE_SHOTS 指定截图目录，PEEKIDE_SLOW 给浏览器限速（倍数），PEEKIDE_WEBKIT 给出 WebKit 可执行文件时改用 WebKit。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before } from 'node:test';
import { fileURLToPath } from 'node:url';
import { webkit } from '@playwright/test';
import { explain, launchChromium, remove, startEnv } from './env.mjs';

export const mod = process.platform === 'darwin' ? 'Meta' : 'Control';
const shots = process.env.PEEKIDE_SHOTS;
const features = fileURLToPath(new URL('../../src/features', import.meta.url));
export const registers = fs.readdirSync(features).flatMap((d) => ['register.ts', 'register.tsx'].filter((f) => fs.existsSync(path.join(features, d, f))).map((f) => `/src/features/${d}/${f}`));
export let env;
let browser, seq = 0;

before(async () => {
  if (shots) fs.mkdirSync(shots, { recursive: true });
  env = await startEnv({ dir: process.env.PEEKIDE_E2E_DIR && path.join(process.env.PEEKIDE_E2E_DIR, String(process.pid)), noBuild: !!process.env.PEEKIDE_NO_BUILD });
  const exe = process.env.PEEKIDE_WEBKIT;
  browser = await (exe ? webkit.launch({ executablePath: exe }) : launchChromium());
});
after(async () => {
  await browser?.close();
  env?.stop();
  if (env) remove(env.dir);
});

/** 每个用例使用自己新建的仓库，互不影响。 */
export function newRepo() {
  const name = `rw-${process.pid}-${++seq}`;
  const cwd = path.join(env.demo, name);
  fs.mkdirSync(cwd);
  const git = (...a) => env.git(name, ...a);
  const read = (p) => fs.readFileSync(path.join(cwd, p), 'utf8');
  const write = (p, s) => fs.writeFileSync(path.join(cwd, p), s);
  let clock = 1_760_000_000;
  const commit = (message, files) => {
    for (const [p, s] of Object.entries(files)) write(p, s);
    git('add', '-A');
    clock += 60;
    git('commit', '-q', '-m', message, '--date', `${clock} +0800`);
    return git('rev-parse', 'HEAD');
  };
  git('init', '-q');
  commit('Initial commit', { 'base.txt': 'base\n', 'shared.txt': 'one\ntwo\nthree\n' });
  const log = (n = 20, ref = 'HEAD') => git('log', '--format=%s', `-${n}`, '--first-parent', ref).split('\n');
  return { name, cwd: fs.realpathSync(cwd), git, read, write, commit, log };
}

/** 反复检查直到为真；仓库结果与页面状态都用它等待。 */
export async function until(check, timeout = 20000) {
  const end = Date.now() + timeout;
  for (;;) {
    // git 换文件时会先删后写，恰好在中间读到“不存在”不算失败。
    if (await (async () => check())().catch((e) => { if (e.code !== 'ENOENT') throw e; })) return;
    if (Date.now() > end) throw new Error(`等待超时：${check}`);
    await new Promise((res) => setTimeout(res, 60));
  }
}

export async function open(r, fn, { ui = {}, theme, query = {}, size = [1360, 860], server = env, prepare } = {}) {
  const ctx = await browser.newContext({ viewport: { width: size[0], height: size[1] }, locale: 'en-US', colorScheme: theme ?? 'dark' });
  const page = await ctx.newPage();
  page.setDefaultTimeout(20000);
  // 模拟慢的机器，用来重现只在流水线上偶发的失败：PEEKIDE_SLOW=8 为慢 8 倍。
  if (process.env.PEEKIDE_SLOW) await (await ctx.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: Number(process.env.PEEKIDE_SLOW) });
  // 其他文件的编译错误遮罩会挡住点击；功能本身的错误由 pageerror 发现。
  await page.addInitScript(() => document.addEventListener('DOMContentLoaded', () => document.head.appendChild(document.createElement('style')).append('vite-error-overlay{display:none}')));
  // 后端的提问会发给所有窗口。同时跑的用例共用一个后端，别的用例弹出的对话框会抢走这里的焦点，还可能被这里回答掉。
  await page.addInitScript((name) => {
    // 多仓库的用例里，仓库在这个目录的下面。
    const mine = (i) => !i.payload.root || i.payload.root.split(/[\\/]/).includes(name);
    const Source = window.EventSource;
    window.EventSource = class extends Source {
      set onmessage(f) {
        super.onmessage = (m) => {
          const e = JSON.parse(m.data);
          if (e.name !== 'interaction' || mine(e.payload)) f(m);
        };
      }
    };
    const { fetch } = window;
    window.fetch = async (url, o) => {
      const r = await fetch(url, o);
      if (!String(o?.body).startsWith('{"cmd":"app.interactions"')) return r;
      const { ok } = await r.json();
      return Response.json({ ok: ok.filter(mine) });
    };
  }, r.name);
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e.stack ?? e)));
  const url = new URL(server.url);
  url.searchParams.set('project', r.cwd);
  url.searchParams.set('lang', 'en');
  for (const [k, v] of Object.entries(query)) url.searchParams.set(k, v);
  await prepare?.(page);
  try {
    await page.goto(url.href);
    await until(() => page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().repos.length > 0), 20000);
    // 长期运行的 vite 不会把启动后新增的 register.ts 加进 glob，这里补齐；已加载的模块不会重复执行。
    await page.evaluate((list) => Promise.all(list.map((f) => import(f).catch((e) => console.error(f, e)))), registers);
    await until(() => page.evaluate(async () => (await import('/src/app/serviceUtil.ts')).hasService('rebaseOnto')));
    await page.evaluate(async (v) => {
      const { setUiState } = await import('/src/state/settings.ts');
      for (const [k, x] of Object.entries(v)) setUiState(k, x);
    }, ui);
    await fn(page);
    assert.deepEqual(errors, []);
  } catch (e) {
    if (shots) await page.screenshot({ path: path.join(shots, `failed-${r.name.split('-').at(-1)}.png`) }).catch(() => {});
    if (errors.length) e.message += `\n${errors.join('\n')}`;
    await explain(e, page);
    throw e;
  } finally {
    await ctx.close();
  }
}

/** 调用服务但不等待：多数服务会先打开对话框。 */
export const call = (page, name, ...args) =>
  page.evaluate(
    async ([n, a]) => {
      const { services } = await import('/src/services.ts');
      void services[n](...a);
    },
    [name, args],
  );
export const action = async (page, id) => {
  const ok = await page.evaluate(async (i) => {
    const { getAction, runAction } = await import('/src/actions/registry.ts');
    const { useProject } = await import('/src/state/project.ts');
    return runAction(i) || `${getAction(i)?.isEnabled} ${JSON.stringify(useProject.getState().repos)}`;
  }, id);
  assert.equal(ok, true);
};
export const commitOf = async (r, rev) => (await env.rpc('log.details', { commits: [{ root: r.cwd, hash: r.git('rev-parse', rev) }] }))[0];
export const dialog = (page, title) => page.getByRole('dialog', { name: title }).or(page.getByRole('alertdialog', { name: title })).last();
export const note = (page, text) => page.locator('.noti-balloon', { hasText: text }).last();
export async function shot(page, name) {
  if (!shots) return;
  for (const theme of ['dark', 'light']) {
    await page.emulateMedia({ colorScheme: theme });
    await page.waitForTimeout(150);
    await page.screenshot({ path: path.join(shots, `${name}-${theme}.png`) });
  }
  await page.emulateMedia({ colorScheme: 'dark' });
}

export const button = (scope, name) => scope.getByRole('button', { name, exact: true });
/** 几个页面同时开着时，浏览器偶尔迟迟不答复测试工具，点击一直等到超时。录过那段时间：页面空闲，按钮就在那里。再点一次即可。 */
export const act = async (page, title, text) => {
  const link = note(page, title).getByText(text, { exact: true });
  // 先单独等它出现：慢的时候 6 秒不够，而且“从没出现”与“点过后收走了”要分得开。
  await link.waitFor();
  await link.click({ timeout: 6000 }).catch(async () => {
    // 也可能点中了只是没答复，提示随即收走，再等就等不到了。有没有真的起作用，由后面的检查判断。
    if (await link.count()) await link.click();
  });
};
export const shared = (a) => `one\n${a}\nthree\n`;

/** main 与 topic 对同一行作了不同修改。 */
export function conflicting() {
  const r = newRepo();
  r.git('checkout', '-q', '-b', 'topic');
  r.commit('Topic change', { 'shared.txt': shared('topic') });
  r.git('checkout', '-q', 'main');
  r.commit('Main change', { 'shared.txt': shared('main') });
  return r;
}
export async function resolve(page, side) {
  const d = dialog(page, 'Conflicts');
  await d.locator('.vl-row', { hasText: 'shared.txt' }).click();
  await button(d, `Accept ${side}`).click();
  await d.waitFor({ state: 'detached' });
}
export const dirty = (r) => r.git('--no-optional-locks', 'status', '--porcelain');

/** 五个互不冲突的提交：c1…c5。 */
export function five() {
  const r = newRepo();
  for (let i = 1; i <= 5; i++) r.commit(`c${i}`, { [`f${i}.txt`]: `${i}\n` });
  return r;
}

/** 把两个仓库放进同一个目录，作为多仓库项目打开。 */
export function groupOf(...repos) {
  const name = `rwg-${process.pid}-${++seq}`;
  fs.mkdirSync(path.join(env.demo, name));
  const cwd = path.join(fs.realpathSync(env.demo), name);
  const members = repos.map((r, i) => {
    fs.renameSync(r.cwd, path.join(cwd, `r${i}`));
    const git = (...a) => env.git(`${name}/r${i}`, ...a);
    const at = (p) => path.join(cwd, `r${i}`, p);
    return { cwd: path.join(cwd, `r${i}`), git, read: (p) => fs.readFileSync(at(p), 'utf8'), write: (p, s) => fs.writeFileSync(at(p), s), log: (n = 10) => git('log', '--format=%s', `-${n}`).split('\n') };
  });
  return { name, cwd, members };
}

/** 等界面看到仓库处于某状态。 */
export const state = (page, want, i = 0) => until(() => page.evaluate(async ([w, n]) => (await import('/src/state/project.ts')).useProject.getState().repos[n]?.state === w, [want, i]));

/** 拦截某个后端命令。reply 返回 undefined 时照常发给后端。 */
export const intercept = (page, cmd, reply) =>
  page.route('**/rpc', async (route) => {
    const body = route.request().method() === 'POST' ? route.request().postDataJSON() : null;
    const r = body?.cmd === cmd ? await reply(body.args) : undefined;
    if (r === undefined) return route.fallback();
    return route.fulfill({ status: 200, headers: { 'access-control-allow-origin': '*' }, contentType: 'application/json', body: JSON.stringify(r) });
  });

/** 仓库里的结果先于界面收尾出现；紧接着再发起操作会被忙碌保护拦下。 */
export const idle = (page, root) => until(() => page.evaluate(async (r) => !(await import('/src/features/rewrite/common.ts')).isBusy(r), root));
