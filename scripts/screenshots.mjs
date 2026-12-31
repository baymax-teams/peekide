/**
 * 重拍 README 里的主图、AI 审查图与调试图：中英文、深浅色各一套。画面里是本仓库自己。需要本机有 Node.js，且已构建过 devserver。
 *   PW_EXE=<Chrome 路径> node scripts/screenshots.mjs [main|review|debug]
 * 界面是 macOS 的样子，要在 Mac 上跑才有苹果的字体。窗口按钮、圆角和投影是系统画的，网页里没有，由 frame 照实补上。
 */
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { launchChromium, remove, startEnv } from '../tests/e2e/env.mjs';
import { isolatedGitEnv } from '../tests/e2e/fixture.mjs';

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const OUT = process.env.OUT ?? path.join(ROOT, 'docs/images');
const only = process.argv[2];
const env = await startEnv({ noBuild: true, project: 'shop-app' });
const browser = await launchChromium();
const [WIDTH, HEIGHT] = [1400, 860];
const page = await (await browser.newContext({ viewport: { width: WIDTH, height: HEIGHT }, deviceScaleFactor: 1.5 })).newPage();
page.setDefaultTimeout(20000);
const board = await (await browser.newContext({ viewport: { width: WIDTH + 96, height: HEIGHT + 104 }, deviceScaleFactor: 1.5 })).newPage();
const url = (project) => {
  const u = new URL(env.url);
  u.searchParams.set('project', project);
  u.searchParams.set('platform', 'macos');
  return u.href;
};
const action = (id) => page.evaluate(async (x) => void (await import('/src/actions/registry.ts')).runAction(x), id);
const open = (root, file, extra = {}) => page.evaluate(async ([r, p, e]) => (await import('/src/services.ts')).services.openFile({ ref: { kind: 'worktree', root: r, path: p }, ...e }), [root, file, extra]);
const root = () => page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path);
const settings = (appearance) => env.rpc('app.patchSettings', { patch: { appearance } });

/** 给画面配上 macOS 的窗口：圆角、投影、左上角的三个按钮（位置见 src-tauri/src/macos_ext.rs）。四周透明。 */
async function frame(png, dark, bar) {
  await board.setContent(`<style>
    body { margin: 0; background: transparent }
    .win { position: absolute; left: 48px; top: 36px; width: ${WIDTH}px; height: ${HEIGHT}px; border-radius: 12px; overflow: hidden;
      box-shadow: 0 0 0 0.5px rgb(0 0 0 / ${dark ? 0.8 : 0.22}), 0 16px 36px rgb(0 0 0 / ${dark ? 0.5 : 0.26}), 0 4px 10px rgb(0 0 0 / 12%) }
    .win::after { content: ''; position: absolute; inset: 0; border-radius: inherit; box-shadow: inset 0 0 0 0.5px rgb(255 255 255 / ${dark ? 0.22 : 0}) }
    img { display: block; width: 100%; height: 100% }
    i { position: absolute; top: ${bar / 2 - 6}px; width: 12px; height: 12px; border-radius: 50%; box-shadow: inset 0 0 0 0.5px rgb(0 0 0 / 14%) }
  </style><div class="win"><img src="data:image/png;base64,${png.toString('base64')}">
    <i style="left:16px;background:#ff5f57"></i><i style="left:36px;background:#febc2e"></i><i style="left:56px;background:#28c840"></i></div>`);
  await board.locator('img').evaluate((e) => e.decode());
  return board.screenshot({ omitBackground: true });
}

/** 四种组合各拍一张；scene 在换语言之后重新摆好画面。 */
async function shoot(name, project, scene) {
  for (const language of ['en', 'zh']) {
    await settings({ language, theme: 'light' });
    await page.goto(url(project));
    await page.locator('.shell').waitFor();
    await scene(language);
    for (const theme of ['light', 'dark']) {
      await settings({ theme });
      // 光标停在空白处，免得带上悬停效果。
      await page.mouse.move(700, 12);
      await page.waitForTimeout(700);
      const bar = await page.locator('.titlebar').first().evaluate((e) => e.offsetHeight);
      fs.writeFileSync(path.join(OUT, `${name}-${language}-${theme}.png`), await frame(await page.screenshot(), theme === 'dark', bar));
    }
  }
}

/** 画面里就是本仓库自己：停在 SCENE 的前两个提交，它们的改动留在工作区里。 */
const SCENE = 'c1a3008';
const repo = path.join(fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'peekide-shots-'))), 'peekide');
const git = (...a) => execFileSync('git', a, { cwd: fs.existsSync(repo) ? repo : ROOT, env: isolatedGitEnv(env.demo), stdio: 'ignore' });
git('clone', '-q', '--branch', 'main', ROOT, repo);
git('checkout', '-q', '-B', 'main', SCENE);
git('reset', '-q', 'HEAD~2');
// 远程分支停在同一处；本机的开发分支与画面无关。
git('update-ref', 'refs/remotes/origin/main', 'HEAD');
for (const b of ['refs/remotes/origin/next', 'refs/remotes/origin/HEAD', 'refs/tags/v0.1.0', 'refs/tags/v0.2.0']) git('update-ref', '--no-deref', '-d', b);
// 应用会问远程有没有新提交，让它问一个停在同一处的副本。
git('clone', '-q', '--bare', repo, `${repo}.git`);
git('remote', 'set-url', 'origin', `${repo}.git`);
await env.rpc('app.patchSettings', { patch: { git: { autoFetch: false }, ui: { 'layout.leftWeight': 0.26, 'layout.bottomWeight': 0.44, 'log.branchesSplit': 0.23, 'log.changesSplit': 0.74 } } });
// 发布脚本没有依赖，有这个目录就不会先问要不要安装。
fs.mkdirSync(path.join(repo, 'node_modules'));

if (!only || only === 'main')
  await shoot('main', repo, async (language) => {
    // 勾好文件、写好说明，正要提交的样子。
    await page.locator('.cmt-tree').getByRole('treeitem').first().waitFor();
    await page.locator('.cmt-tree').getByRole('treeitem').first().locator('.tr-check').click();
    const message = page.locator('.cmt-panel .cm-content');
    await message.click();
    await page.keyboard.press('Meta+a');
    await page.keyboard.type(language === 'zh' ? 'feat: 选中代码求值时先显示，按回车才执行' : 'feat: show the selected code first, evaluate it on Enter');
    await open(await root(), 'src/features/debug/EvaluateDialog.tsx', { annotate: true, line: 66 });
    await page.locator('.ann-cell').first().waitFor();
    await page.locator('.log-table .vl-row').nth(1).click();
    await page.waitForTimeout(1200);
  });

if (!only || only === 'debug') {
  const file = 'scripts/release.mjs';
  const line = fs.readFileSync(path.join(repo, file), 'utf8').split('\n').findIndex((l) => l.includes('return mine.slice('));
  const { id } = await env.rpc('project.open', { path: repo });
  await env.rpc('run.save', { project: id, shared: false, config: { id: '', name: 'release notes', type: 'node', program: file, args: ['notes', '0.4.0'] } });
  await env.rpc('debug.setBreakpoint', { project: id, breakpoint: { file: { root: repo, path: file }, line, condition: "version === '0.4.0'" } });
  await shoot('debug', repo, async () => {
    await action('toolWindow.files');
    await open(await root(), file, { line });
    await page.locator('[data-editor-active] .cm-line').first().waitFor();
    const live = (await env.rpc('debug.sessions', { project: id })).filter((s) => s.phase !== 'ended');
    if (!live.length) await action('debug.start');
    else await action('toolWindow.debug');
    await page.locator('.dbg-line').first().waitFor();
    await page.waitForTimeout(1500);
  });
  for (const s of (await env.rpc('run.list', { project: id })).sessions) if (s.phase !== 'exited') await env.rpc('run.stop', { session: s.id });
}
if (!only || only === 'review') {
  const { id } = await env.rpc('project.open', { path: repo });
  const base = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: repo, encoding: 'utf8' }).trim();
  /** 从干净的工作区开始一轮，再把那两个提交的改动放回来：一个中途提交了，一个还没有。 */
  const round = async (title) => {
    git('reset', '-q', base);
    git('stash', '-u');
    for (const r of (await env.rpc('review.get', { project: id })).rounds) await env.rpc('review.removeRound', { project: id, id: r.id });
    await env.rpc('review.start', { project: id, title });
    git('stash', 'pop');
    git('add', 'src/state');
    git('commit', '-qm', "fix: a setting changed right after Don't ask again keeps the later choice");
  };
  await env.rpc('mcp.enable', { enabled: true });
  const mcp = await env.rpc('mcp.status', {});
  const [evaluate, view] = ['src/features/debug/EvaluateDialog.tsx', 'src/features/debug/DebugView.tsx'];
  const comment = async (file, code, text, reply) => {
    const line = fs.readFileSync(path.join(repo, file), 'utf8').split(/\r?\n/).findIndex((l) => l.includes(code));
    const made = await env.rpc('review.comment', { project: id, file: { root: repo, path: file }, line, code, text });
    // 和 AI 一样，经 MCP 领走并说明做了什么。
    if (reply) await fetch(mcp.url, { method: 'POST', headers: { authorization: `Bearer ${mcp.token}`, 'content-type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'resolve_comment', arguments: { project: repo, id: made, note: reply } } }) });
  };
  await shoot('review', repo, async (language) => {
    const zh = language === 'zh';
    await round(zh ? '求值：先显示，再执行' : 'Evaluate: show first, then run');
    for (const c of (await env.rpc('review.get', { project: id })).comments) await env.rpc('review.removeComment', { project: id, id: c.id });
    await comment(evaluate, 'start && run()', zh ? '选中的代码可能会删数据，打开窗口时不要执行' : 'The selected code may delete data. Do not run it when the window opens', zh ? '已改：先显示出来，按回车才执行' : 'Done: it is shown first and runs on Enter');
    await comment(view, 'varMenu(node, showValue)', zh ? '改名以后，别处还有用到旧名字的吗？' : 'Is the old name still used anywhere else?');
    // 差异要看得全，只留左边这一个窗口。
    if (await page.locator('.tw-header').count()) await action('toolWindow.hideAll');
    await page.locator('.tw-header').first().waitFor({ state: 'hidden' });
    await page.evaluate(async () => (await import('/src/features/review/store.ts')).showReview());
    // 差异里的“共几个文件”以打开那一刻的列表为准，先等它读完。
    await page.locator('.review-sum').getByText(zh ? '6 个文件' : '6 files').waitFor();
    await page.locator('.review').getByText('EvaluateDialog.tsx', { exact: true }).dblclick();
    await page.locator('[data-editor-active] .cm-line').first().waitFor();
    await page.waitForTimeout(1500);
  });
}
await browser.close();
env.stop();
for (const d of [path.dirname(repo), env.dir]) remove(d);
process.exit(0);
