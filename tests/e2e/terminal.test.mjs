// 内置终端：输入输出、点文件跳转、多个标签、快捷键不被吞、在终端中运行的配置。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const win = process.platform === 'win32';
const withProject = (name, fn) => {
  const dir = temp(name);
  fs.mkdirSync(path.join(dir, 'src'));
  fs.writeFileSync(path.join(dir, 'src/main.ts'), 'one\ntwo\nthree\n');
  fs.writeFileSync(path.join(dir, 'say.js'), `console.log('\\x1b[32m错误在\\x1b[0m src/main.ts:2:1 看这里');`);
  fs.writeFileSync(path.join(dir, 'ask.js'), `process.stdout.write('name? ');process.stdin.once('data', (d) => { console.log('hi ' + String(d).trim() + ' tty=' + process.stdout.isTTY); process.exit(0); });`);
  return open(async (page) => {
    await page.evaluate(async ([d, shell]) => {
      (await import('/src/state/settings.ts')).setUiState('terminal.shell', shell);
      await (await import('/src/app/projects.ts')).openProjectPath(d, 'this');
    }, [dir, win ? 'cmd' : 'sh']);
    await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
    /** 屏幕上的全部文字。 */
    const text = () => page.evaluate(() => [...document.querySelectorAll('.terms-pane:not([hidden]) .xterm-rows > div, .run-pane:not([hidden]) .xterm-rows > div')].map((r) => r.textContent.replace(/\u00a0/g, ' ').trimEnd()).join('\n'));
    await fn({ page, dir, text });
  });
};

test('输入命令、点输出里的文件、新标签、收起再打开内容还在', () =>
  withProject('终端 基本', async ({ page, text }) => {
    await page.keyboard.press('Alt+F12');
    await page.locator('.xterm-rows').waitFor({ timeout: 15000 });
    await until(async () => /[>$#]\s*$/m.test(await text()), 'prompt', 15000);
    // 前面的按键送得慢、后面的快，顺序也不能乱。
    let n = 0;
    const slow = async (route) => {
      if (route.request().postDataJSON()?.cmd === 'terminal.write') await new Promise((r) => setTimeout(r, n++ ? 0 : 500));
      await route.continue().catch(() => {});
    };
    await page.route('**/rpc', slow);
    await page.keyboard.type('node say.js\n');
    await until(async () => (await text()).includes('错误在 src/main.ts:2:1 看这里'), 'output', 15000);
    await page.unroute('**/rpc', slow);
    // 光标会闪，但不能用一直占着 CPU 的无限动画。
    assert.deepEqual(await page.evaluate(() => document.getAnimations().filter((a) => a.effect.getTiming().iterations === Infinity).map((a) => a.animationName)), []);
    const off = page.locator('.term-cursor-off');
    await off.waitFor();
    await off.waitFor({ state: 'detached' });
    await shot(page, 'terminal');
    const row = page.locator('.xterm-rows > div', { hasText: '看这里' }).last();
    const box = await row.boundingBox();
    const cell = await page.evaluate(() => document.querySelector('.xterm-screen').clientWidth / document.querySelector('.xterm-rows > div').parentElement.clientWidth);
    assert.ok(cell);
    // “错误在 ”占 7 格，文件名从第 8 格开始。
    const unit = await page.evaluate(async () => (await import('/src/features/terminal/store.ts')).useTerminals.getState().tabs[0].pane.term.dimensions?.css.cell.width ?? 8);
    await page.mouse.move(box.x + unit * 12, box.y + box.height / 2);
    await page.waitForTimeout(600);
    await page.mouse.click(box.x + unit * 12, box.y + box.height / 2);
    await page.locator('[data-editor-area] [role=tab]', { hasText: 'main.ts' }).waitFor();
    await page.locator('.statusbar').getByText('2:1').waitFor();

    await page.getByRole('button', { name: 'New Terminal' }).click();
    await until(async () => (await page.locator('.terms-bar [role=tab]').count()) === 2, 'second tab');
    await page.locator('.terms-bar [role=tab]').first().click();
    await until(async () => (await text()).includes('看这里'), 'kept');
    // 终端有焦点时，切换窗口的键仍归应用。
    await page.keyboard.press('Alt+F12');
    await page.locator('.xterm-rows').first().waitFor({ state: 'hidden' });
    await page.keyboard.press('Alt+F12');
    await until(async () => (await text()).includes('看这里'), 'still there');
    // 收起后马上又打开（机器忙时，收起的善后排在后面）：焦点留在终端。
    const inside = await page.evaluate(async () => {
      const { setToolWindowVisible } = await import('/src/state/layout.ts');
      const real = window.setTimeout;
      const late = [];
      window.setTimeout = (f, ms, ...a) => (ms ? real(f, ms, ...a) : (late.push(f), 0));
      setToolWindowVisible('terminal', false);
      window.setTimeout = real;
      setToolWindowVisible('terminal', true);
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      document.querySelector('.terms-pane:not([hidden]) .term-host').focus();
      late.forEach((f) => f());
      return !!document.activeElement.closest('[data-tool-window=terminal]') && late.length > 0;
    });
    assert.ok(inside, 'focus stays in the terminal');
    await page.keyboard.type('exit\n');
    await until(async () => (await page.locator('.terms-bar [role=tab]').count()) === 1, 'closed on exit', 15000);
  }));

test('写满一行时，最后一个字完整地在画面里', () =>
  withProject('终端 满行', async ({ page, text }) => {
    await page.keyboard.press('Alt+F12');
    await until(async () => /[>$#]\s*$/m.test(await text()), 'prompt', 15000);
    await page.keyboard.type(`node -e "process.stdout.write('W'.repeat(process.stdout.columns)+String.fromCharCode(10))"`);
    await page.keyboard.press('Enter');
    await until(async () => /W{60,}/.test(await text()), 'a full line', 15000);
    const [right, edge] = await page.evaluate(() => {
      const row = [...document.querySelectorAll('.xterm-rows > div')].find((r) => /^W{60,}\s*$/.test(r.textContent));
      const range = document.createRange();
      range.selectNodeContents(row);
      return [range.getBoundingClientRect().right, document.querySelector('.xterm-screen').getBoundingClientRect().right];
    });
    assert.ok(right <= edge + 0.5, `the line ends at ${right}, the screen at ${edge}`);
  }));

test('配置选了在终端中运行：可以直接输入，程序认得出终端', () =>
  withProject('终端 运行', async ({ page, dir, text }) => {
    const { id } = await env().rpc('project.open', { path: dir });
    await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'ask', type: 'node', program: 'ask.js', terminal: true } });
    await action(page, 'toolWindow.run');
    await page.locator('.run-side').getByRole('treeitem').filter({ hasText: 'ask' }).first().dblclick();
    await until(async () => (await text()).includes('name?'), 'question', 15000);
    await page.locator('.run-pane .xterm').click();
    await page.keyboard.type('Ann\n');
    await until(async () => (await text()).includes('hi Ann tty=true'), 'answer', 15000);
    await page.locator('.run-pane').getByText('Process finished with exit code 0').waitFor({ timeout: 15000 });
    await env().rpc('project.close', { project: id });
  }));
