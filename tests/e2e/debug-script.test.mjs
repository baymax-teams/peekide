// Node.js 与 Python 的断点调试：在源文件里打断点、停下、看值、改值、子进程、下载调试器的询问。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { debug, mac, start } from './debug-lib.mjs';
import { action, button, dialog, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(() => setup());
after(teardown);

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
    await d.win.locator('[data-debug-evaluate]').fill('sum + i.qty * 10');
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

test('刚在断点上面加了一行就关掉标签：断点的行号也记对了', async () => {
  const dir = temp('断点 移动');
  fs.writeFileSync(path.join(dir, 'app.js'), 'const a = 1;\nconst b = 2;\nconsole.log(a + b);\n');
  const { id } = await env().rpc('project.open', { path: dir });
  await open(async (page) => {
    const d = await start(page, dir, 'app.js');
    await d.gutter(3);
    const line = async () => (await env().rpc('debug.points', { project: id })).breakpoints[0]?.line;
    await until(async () => (await line()) === 2, 'set');
    await d.line(1).click();
    await page.keyboard.press('Home');
    await page.keyboard.type('// x\n');
    await page.evaluate(async () => {
      const { closeEditors, useLayout } = await import('/src/state/layout.ts');
      await closeEditors(useLayout.getState().editors.map((e) => e.id));
    });
    await until(async () => (await line()) === 3, 'moved along');
    assert.equal(fs.readFileSync(path.join(dir, 'app.js'), 'utf8').split('\n')[3], 'console.log(a + b);');
  });
  await env().rpc('project.close', { project: id });
});

test('数组、Map 看成表格：滚动加载、改表达式筛选、复制、看不成的说明', async () => {
  const dir = temp('表格');
  fs.writeFileSync(path.join(dir, 'app.js'), "const rows = Array.from({ length: 1000 }, (_, i) => ({ name: 'n' + i, qty: i }));\nconst map = new Map([['k', { a: 1 }]]);\nconsole.log(rows.length, map.size);\n");
  const { id } = await env().rpc('project.open', { path: dir });
  await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'app', type: 'node', program: 'app.js' } });
  await open(async (page) => {
    const d = await start(page, dir, 'app.js');
    await d.gutter(3);
    await until(async () => (await env().rpc('debug.points', { project: id })).breakpoints.length === 1, 'set');
    await d.line(1).click();
    await debug(page);
    await d.stop(3);
    await page.locator('.dbg-tree').getByRole('treeitem').filter({ hasText: /^rows/ }).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'View as Table…' }).click();
    const box = dialog(page);
    const row = (n) => box.locator('.vt-row').filter({ hasText: n });
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await row('n0').first().waitFor();
    await box.getByText('Array: 1000 × 2').waitFor();
    assert.deepEqual(await box.getByRole('columnheader').allInnerTexts(), ['', 'name', 'qty']);
    await box.locator('.vl-scroll').evaluate((e) => (e.scrollTop = e.scrollHeight));
    await row('n999').waitFor();
    // 右键复制的是指着的那一格。
    await row('n999').getByText('n999').click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Copy Column Name' }).click();
    await until(async () => (await page.evaluate(() => navigator.clipboard.readText())) === 'name', 'copied');
    const show = async (expression) => {
      await box.getByLabel('Expression').fill(expression);
      await page.keyboard.press('Enter');
    };
    await show('rows.filter((r) => r.qty > 997)');
    await box.getByText('Array: 2 × 2').waitFor();
    assert.deepEqual((await box.locator('.vl-scroll .vt-row').allInnerTexts()).map((t) => t.split(/\s+/).filter(Boolean).join(' ')), ['0 n998 998', '1 n999 999']);
    await show('map');
    await box.getByText('Map: 1 × 1').waitFor();
    await show('rows.length');
    await box.getByText('This value cannot be shown as a table: Number').waitFor();
    await show('rows.map((r) => [r.qty])');
    await box.getByText('Array: 1000 × 1').waitFor();
    await shot(page, 'debug-table');
    await page.keyboard.press('Escape');
    await page.locator('.dbg-table').waitFor({ state: 'detached' });
  });
  await env().rpc('project.close', { project: id });
});

test('选中代码右键求值；显示执行点；调试的程序不出现在“运行”窗口', async () => {
  const dir = temp('求值');
  fs.writeFileSync(path.join(dir, 'app.js'), 'function add(order) {\n  const total = order.qty * order.price;\n  return total;\n}\nconsole.log(\'sum\', add({ qty: 2, price: 5, tags: [\'a\', \'b\'] }));\n');
  fs.writeFileSync(path.join(dir, 'other.js'), '// other\n');
  const { id } = await env().rpc('project.open', { path: dir });
  await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'app', type: 'node', program: 'app.js' } });
  await open(async (page) => {
    const d = await start(page, dir, 'app.js');
    await d.gutter(3);
    await until(async () => (await env().rpc('debug.points', { project: id })).breakpoints.length === 1, 'set');
    await d.line(1).click();
    await debug(page);
    await d.stop(3);
    // 选中 order.qty * order.price，从右键菜单打开求值窗口。
    const pick = (line, from, to) => page.evaluate(async ([l, a, b]) => {
      const { openFiles } = await import('/src/features/history/target.ts');
      const { view } = [...openFiles.values()].find((f) => f.handle).handle;
      const at = view.state.doc.line(l).from;
      view.dispatch({ selection: { anchor: at + a, head: at + b } });
    }, [line, from, to]);
    await pick(2, 16, 39);
    await d.line(2).locator('span').last().click({ button: 'right' });
    await page.getByRole('menuitem', { name: /Evaluate Expression/ }).click();
    const box = dialog(page);
    const child = (name) => box.locator('[role=treeitem][aria-level="2"]').filter({ hasText: name });
    assert.equal(await box.getByLabel('Expression', { exact: true }).inputValue(), 'order.qty * order.price');
    // 选中的代码可能会改数据：先给看，按回车才执行。
    await box.getByText('press Enter').waitFor();
    await page.waitForTimeout(300);
    assert.equal(await box.getByRole('treeitem').count(), 0);
    await page.keyboard.press('Enter');
    await box.getByRole('treeitem').first().getByText('10', { exact: true }).waitFor();
    // 改一改再求；对象直接展开。
    await box.getByLabel('Expression', { exact: true }).fill('order');
    await page.keyboard.press('Enter');
    await child('price').getByText('5', { exact: true }).waitFor();
    // 对里面的一项接着求值，再退回来。
    await child('tags').click({ button: 'right' });
    await page.getByRole('menuitem', { name: /Evaluate Expression/ }).click();
    await until(async () => (await box.getByLabel('Expression', { exact: true }).inputValue()) === 'order.tags', 'the item itself');
    await box.getByRole('treeitem').nth(1).getByText('"a"').waitFor();
    await shot(page, 'debug-evaluate');
    await box.getByRole('button', { name: 'Previous Expression' }).click();
    await child('price').waitFor();
    assert.equal(await box.getByLabel('Expression', { exact: true }).inputValue(), 'order');
    // 改里面的值：右键菜单与 F2 都行，改完看到的是新值。
    const set = async (value) => {
      await page.getByRole('dialog', { name: 'Set Value' }).getByRole('textbox').fill(value);
      await page.keyboard.press('Enter');
      await child('price').getByText(value, { exact: true }).waitFor();
    };
    await child('price').click({ button: 'right' });
    await page.getByRole('menuitem', { name: /Set Value/ }).click();
    await set('7');
    await child('price').click();
    await page.keyboard.press('F2');
    await set('5');
    // 带调用的表达式改完只重读结果，不能再执行一遍。
    await box.getByLabel('Expression', { exact: true }).fill('((globalThis.made = (globalThis.made ?? 0) + 1), { price: 1, made: globalThis.made })');
    await page.keyboard.press('Enter');
    await child('made').getByText('1', { exact: true }).waitFor();
    await child('price').click();
    await page.keyboard.press('F2');
    await set('9');
    await child('made').getByText('1', { exact: true }).waitFor();
    await box.getByLabel('Expression', { exact: true }).fill('order.nope.x');
    await page.keyboard.press('Enter');
    await box.locator('.dbg-bad').waitFor();
    await box.getByLabel('Expression', { exact: true }).fill('order.qty');
    await button(page, 'Add to Watches').click();
    await d.value('order.qty').getByText('2', { exact: true }).waitFor();

    // 翻到别的文件，再跳回停下的那一行。
    await page.evaluate(async (root) => (await import('/src/services.ts')).services.openFile({ ref: { kind: 'worktree', root, path: 'other.js' } }), dir);
    await page.getByRole('tab', { name: 'other.js', selected: true }).waitFor();
    await action(page, 'debug.executionPoint');
    await page.getByRole('tab', { name: 'app.js', selected: true }).waitFor();
    await d.stop(3);

    // “运行”窗口里它没有在运行，也没有控制台。
    await action(page, 'toolWindow.run');
    const run = page.locator('[data-tool-window="run"]');
    await run.getByRole('treeitem', { name: /app/ }).click();
    assert.equal(await run.locator('.run-pane').count(), 0);
    assert.equal(await run.getByText('Running').count(), 0);
    await action(page, 'debug.resume');
    await until(async () => (await env().rpc('run.list', { project: id })).sessions.every((x) => x.phase === 'exited'), 'finished', 15000);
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
