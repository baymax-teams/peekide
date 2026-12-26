/**
 * 重拍 README 里的主图与调试图：中英文、深浅色各一套。需要本机有 JDK 17 以上，且已构建过 devserver。
 *   PW_EXE=<Chrome 路径> node scripts/screenshots.mjs [main|debug]
 */
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from '@playwright/test';
import { browserExecutable, startEnv } from '../tests/e2e/env.mjs';
import { isolatedGitEnv } from '../tests/e2e/fixture.mjs';

const OUT = fileURLToPath(new URL('../docs/images/', import.meta.url));
const only = process.argv[2];
const env = await startEnv({ noBuild: true, project: 'shop-app' });
const browser = await chromium.launch({ executablePath: browserExecutable() });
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

if (only !== 'debug')
  await shoot('main', path.join(env.demo, 'shop-app'), async () => {
    await page.locator('.cmt-tree').getByRole('treeitem').first().waitFor();
    await open(await root(), 'src/order.ts', { annotate: true });
    await page.locator('.ann-cell').first().waitFor();
    await page.getByText('Rename http.ts').first().click();
    await page.waitForTimeout(900);
  });

const JAVA = `package demo.order;

import java.util.*;

public class OrderService {
    record Item(String name, int count, double price) {}

    private final Map<String, Item> stock = new LinkedHashMap<>();

    double total(List<Item> items, double discount) {
        double sum = 0;
        for (Item item : items) {
            double line = item.count() * item.price();
            sum += line;
        }
        return sum * (1 - discount);
    }

    public static void main(String[] args) throws Exception {
        OrderService service = new OrderService();
        service.stock.put("cup", new Item("茶杯", 3, 12.5));
        service.stock.put("pot", new Item("茶壶", 1, 88.0));
        service.stock.put("tray", new Item("茶盘", 2, 45.0));
        System.out.println("total " + service.total(new ArrayList<>(service.stock.values()), 0.1));
        Thread.sleep(600_000);
    }
}
`;
if (only !== 'main') {
  const dir = path.join(fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'slimstudio-shots-'))), 'shop-api');
  const file = 'src/main/java/demo/order/OrderService.java';
  const put = (p, t) => (fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true }), fs.writeFileSync(path.join(dir, p), t));
  put(file, JAVA);
  put('README.md', '# shop-api\n');
  put('docs/order.md', '# Orders\n');
  put('.gitignore', 'target/\n');
  const { sdks } = await env.rpc('sdk.list');
  const jdk = sdks.find((s) => s.kind === 'java' && parseInt(s.version, 10) >= 17)?.home;
  if (!jdk) throw new Error('JDK 17 or later is required');
  const exe = (n) => path.join(jdk, 'bin', process.platform === 'win32' ? `${n}.exe` : n);
  execFileSync(exe('javac'), ['-g', '-encoding', 'UTF-8', '-d', 'target/classes', file], { cwd: dir });
  execFileSync(exe('jar'), ['cfe', 'target/app.jar', 'demo.order.OrderService', '-C', 'target/classes', '.'], { cwd: dir });
  const git = (...a) => execFileSync('git', a, { cwd: dir, env: isolatedGitEnv(env.demo), stdio: 'ignore' });
  git('init', '-q');
  git('add', '-A');
  git('commit', '-qm', 'Order totals');
  const { id } = await env.rpc('project.open', { path: dir });
  const { id: config } = await env.rpc('run.save', { project: id, shared: false, config: { id: '', name: 'OrderService', type: 'jar', jar: 'target/app.jar', sdk: jdk } });
  await env.rpc('debug.setBreakpoint', { project: id, breakpoint: { file: { root: dir, path: file }, line: 13, condition: 'item.price() > 50' } });
  void config;
  await shoot('debug', dir, async () => {
    await action('toolWindow.files');
    await open(await root(), file, { line: 13 });
    await page.locator('[data-editor-active] .cm-line').first().waitFor();
    const { sessions } = await env.rpc('debug.sessions', { project: id }).then((l) => ({ sessions: l.filter((s) => s.phase !== 'ended') }));
    if (!sessions.length) await page.keyboard.press('Shift+F9');
    else await action('toolWindow.debug');
    await page.locator('.dbg-line').first().waitFor();
    await page.waitForTimeout(1500);
  });
  for (const s of (await env.rpc('run.list', { project: id })).sessions) if (s.phase !== 'exited') await env.rpc('run.stop', { session: s.id });
}
await browser.close();
env.stop();
process.exit(0);
