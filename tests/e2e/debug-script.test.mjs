// Node.js 与 Python 的断点调试：在源文件里打断点、停下、看值、改值、子进程、下载调试器的询问。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, button, dialog, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(() => setup());
after(teardown);

const mac = process.platform === 'darwin';
/** 打开目录与文件，返回操作编辑器和调试窗口的函数。 */
async function start(page, dir, file) {
  await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
  await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
  const root = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path);
  const show = (f) => page.evaluate(async ([root, path]) => (await import('/src/features/search/nav.ts')).jump({ root, path }), [root, f]);
  await show(file);
  const editor = page.locator('[data-editor-active]');
  const line = (n) => editor.locator('.cm-line').nth(n - 1);
  const win = page.locator('[data-tool-window=debug]');
  await line(1).waitFor();
  return {
    show, editor, line, win,
    gutter: async (n) => {
      // 调试窗口打开后编辑器变矮，靠下的行可能被挡住。
      await line(n).scrollIntoViewIfNeeded();
      const b = await line(n).boundingBox();
      const g = await editor.locator('.dbg-gutter').first().boundingBox();
      await page.mouse.click(g.x + 7, b.y + b.height / 2);
    },
    stop: (n) => until(async () => (await editor.locator('.dbg-line').count()) && (await line(n).evaluate((e) => e.classList.contains('dbg-line'))), `stopped at ${n}`, 25000),
    value: (name) => win.getByRole('treeitem').filter({ has: page.locator('.dbg-name', { hasText: new RegExp(`^${name.replace(/[.()[\]+*{}$`]/g, '\\$&')}$`) }) }).first(),
  };
}
const debug = (page) => page.keyboard.press(mac ? 'Control+d' : 'Shift+F9');

test('TypeScript：断点打在源文件里，停下看值、悬停、改值、单步', async () => {
  const dir = temp('调试 ts');
  const write = (f, t) => (fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true }), fs.writeFileSync(path.join(dir, f), t));
  write('src/shop.ts', 'interface Item {\n  name: string;\n  qty: number;\n}\n\nexport function total(items: Item[]): number {\n  let sum = 0;\n  for (const i of items) {\n    sum += i.qty;\n  }\n  return sum;\n}\n\nconst items: Item[] = [{ name: \'cup\', qty: 2 }, { name: \'pot\', qty: 3 }];\nconsole.log(\'total\', total(items));\n');
  const tsc = path.resolve('node_modules/typescript/bin/tsc');
  execFileSync(process.execPath, [tsc, '--outDir', 'dist', '--rootDir', 'src', '--sourceMap', '--module', 'commonjs', '--ignoreConfig', '--types', '', 'src/shop.ts'], { cwd: dir, stdio: 'ignore' });
  const { id } = await env().rpc('project.open', { path: dir });
  await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'shop', type: 'node', program: 'dist/shop.js', env: { NO_COLOR: '1' } } });
  await open(async (page) => {
    const d = await start(page, dir, 'src/shop.ts');
    // 用键盘加、去掉断点，行号旁都要马上看得见，不必等鼠标移过去。
    await d.line(7).click();
    for (const n of [1, 0]) {
      await page.keyboard.press(mac ? 'Meta+F8' : 'Control+F8');
      await until(async () => (await d.editor.locator('.dbg-gutter .dbg-point').count()) === n, `${n} points shown`);
    }
    await d.gutter(9);
    await until(async () => (await env().rpc('debug.points', { project: id })).breakpoints.length === 1, 'set');
    await d.line(1).click();
    await debug(page);
    await d.stop(9);
    await d.value('i').getByText('{name: "cup", qty: 2}').waitFor();
    await d.win.getByRole('option', { name: /total:9, shop.ts/ }).waitFor();
    await d.editor.locator('.dbg-inline', { hasText: 'sum: 0' }).first().waitFor();
    // 展开、监视、改值。
    await d.value('i').dblclick();
    await d.value('qty').getByText('2', { exact: true }).waitFor();
    await d.win.getByLabel('Evaluate').fill('sum + i.qty * 10');
    await page.keyboard.press('Enter');
    await d.value('sum + i.qty * 10').getByText('20', { exact: true }).waitFor();
    await d.value('sum').click();
    await page.keyboard.press('F2');
    await dialog(page).locator('input').fill('100');
    await page.keyboard.press('Enter');
    await d.value('sum + i.qty * 10').getByText('120', { exact: true }).waitFor();
    await d.value('sum').getByText('100', { exact: true }).waitFor();
    // Node 自己的栈帧不列出来。
    assert.equal(await d.win.locator('.dbg-frame').count(), 2);
    await shot(page, 'debug-ts');
    await action(page, 'debug.stepOver');
    await d.stop(8);
    await d.gutter(9);
    await until(async () => !(await env().rpc('debug.points', { project: id })).breakpoints.length, 'removed');
    await d.win.getByRole('tab', { name: 'Console' }).click();
    await action(page, 'debug.resume');
    await d.win.getByText('total 105').waitFor({ timeout: 15000 });
    assert.equal(await d.win.getByText('Debugger attached').count(), 0);
  });
  await env().rpc('project.close', { project: id });
});

test('Python：没有调试器时先询问再下载；停下、单步', async (t) => {
  const { sdks } = await env().rpc('sdk.list');
  if (!sdks.some((s) => s.kind === 'python')) return t.skip('没有 Python');
  const dir = temp('调试 py');
  fs.writeFileSync(path.join(dir, 'shop.py'), 'def total(items):\n    s = 0\n    for name, qty in items.items():\n        s += qty  # add\n    return s\n\n\nprint("total", total({"cup": 2, "pot": 3}))\n');
  const { id } = await env().rpc('project.open', { path: dir });
  await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'shop', type: 'python', program: 'shop.py' } });
  await open(async (page) => {
    const d = await start(page, dir, 'shop.py');
    await d.gutter(4);
    await until(async () => (await env().rpc('debug.points', { project: id })).breakpoints.length === 1, 'set');
    await d.line(1).click();
    await debug(page);
    // 环境里自带 debugpy 时不会问。
    const ask = dialog(page).getByText('debugpy');
    await Promise.race([ask.waitFor({ timeout: 20000 }), d.editor.locator('.dbg-line').first().waitFor({ timeout: 20000 })]);
    if (await ask.count()) {
      await shot(page, 'debug-ask');
      await button(page, 'Download and Debug').click();
    }
    await until(async () => await d.editor.locator('.dbg-line').count(), 'stopped', 120000);
    await d.stop(4);
    await d.value('name').getByText("'cup'").waitFor();
    await d.editor.locator('.dbg-inline', { hasText: 's: 0' }).first().waitFor();
    await d.win.getByRole('option', { name: /total:4, shop/ }).waitFor();
    await page.keyboard.press('F8');
    await d.stop(3);
    await d.value('s').getByText('2', { exact: true }).waitFor();
    await shot(page, 'debug-py');
    await d.gutter(4);
    await until(async () => !(await env().rpc('debug.points', { project: id })).breakpoints.length, 'removed');
    await action(page, 'debug.resume');
    await d.win.getByRole('tab', { name: 'Console' }).click();
    await d.win.getByText('total 5').waitFor({ timeout: 15000 });
  });
  await env().rpc('project.close', { project: id });
});

test('附加对话框按语言给出端口与启动办法', async () => {
  const dir = temp('附加');
  fs.writeFileSync(path.join(dir, 'a.js'), '');
  const { id } = await env().rpc('project.open', { path: dir });
  await open(async (page) => {
    await start(page, dir, 'a.js');
    await action(page, 'debug.attach');
    await dialog(page).getByLabel('Language').click();
    await page.getByRole('option', { name: 'Node.js' }).click();
    await dialog(page).getByText('node --inspect').waitFor();
    assert.equal(await dialog(page).getByLabel('Port').inputValue(), '9229');
    await shot(page, 'debug-attach');
    await button(page, 'Cancel').click();
  });
  await env().rpc('project.close', { project: id });
});
