/**
 * 重拍 README 里的主图与调试图：中英文、深浅色各一套。画面里是本仓库自己。需要本机有 Node.js，且已构建过 devserver。
 *   PW_EXE=<Chrome 路径> node scripts/screenshots.mjs [main|debug]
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
const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1.5625 })).newPage();
page.setDefaultTimeout(20000);
const url = (project) => {
  const u = new URL(env.url);
  u.searchParams.set('project', project);
  u.searchParams.set('platform', 'windows');
  return u.href;
};
const action = (id) => page.evaluate(async (x) => void (await import('/src/actions/registry.ts')).runAction(x), id);
const open = (root, file, extra = {}) => page.evaluate(async ([r, p, e]) => (await import('/src/services.ts')).services.openFile({ ref: { kind: 'worktree', root: r, path: p }, ...e }), [root, file, extra]);
const root = () => page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path);
const settings = (appearance) => env.rpc('app.patchSettings', { patch: { appearance } });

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
      await page.screenshot({ path: path.join(OUT, `${name}-${language}-${theme}.png`) });
    }
  }
}

/** 画面里就是本仓库自己：停在 SCENE 的前两个提交，它们的改动留在工作区里。 */
const SCENE = '8192de6';
const repo = path.join(fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'slimstudio-shots-'))), 'slimstudio');
const git = (...a) => execFileSync('git', a, { cwd: fs.existsSync(repo) ? repo : ROOT, env: isolatedGitEnv(env.demo), stdio: 'ignore' });
git('clone', '-q', '--branch', 'main', ROOT, repo);
git('checkout', '-q', '-B', 'main', SCENE);
git('reset', '-q', 'HEAD~2');
// 远程分支停在同一处；本机的开发分支与画面无关。
git('update-ref', 'refs/remotes/origin/main', 'HEAD');
for (const b of ['refs/remotes/origin/slimstudio', 'refs/remotes/origin/HEAD', 'refs/tags/v0.1.0', 'refs/tags/v0.2.0']) git('update-ref', '--no-deref', '-d', b);
// 应用会问远程有没有新提交，让它问一个停在同一处的副本。
git('clone', '-q', '--bare', repo, `${repo}.git`);
git('remote', 'set-url', 'origin', `${repo}.git`);
await env.rpc('app.patchSettings', { patch: { git: { autoFetch: false } } });
// 发布脚本没有依赖，有这个目录就不会先问要不要安装。
fs.mkdirSync(path.join(repo, 'node_modules'));

if (only !== 'debug')
  await shoot('main', repo, async () => {
    await page.locator('.cmt-tree').getByRole('treeitem').first().waitFor();
    await open(await root(), 'crates/core/src/modules/lang/mod.rs', { annotate: true, line: 251 });
    await page.locator('.ann-cell').first().waitFor();
    await page.locator('.log-table .vl-row').nth(1).click();
    await page.waitForTimeout(1200);
  });

if (only !== 'main') {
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
    if (!live.length) await page.keyboard.press('Shift+F9');
    else await action('toolWindow.debug');
    await page.locator('.dbg-line').first().waitFor();
    await page.waitForTimeout(1500);
  });
  for (const s of (await env.rpc('run.list', { project: id })).sessions) if (s.phase !== 'exited') await env.rpc('run.stop', { session: s.id });
}
await browser.close();
env.stop();
for (const d of [path.dirname(repo), env.dir]) remove(d);
process.exit(0);
