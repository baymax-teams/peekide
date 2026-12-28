// Go 与 Rust 的断点调试：从测试函数旁的按钮启动、下载调试器的询问、停下看值、panic 时停在自己的代码。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { debug, mac, start } from './debug-lib.mjs';
import { action, button, dialog, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(() => setup());
after(teardown);

const has = (cmd) => {
  try {
    execFileSync(cmd, [cmd === 'go' ? 'version' : '--version'], { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
};
/** 同意下载调试器，等它停下；已经有调试器时不会问。 */
async function stopped(page, d, name, line) {
  const ask = dialog(page).getByText(name);
  const point = d.editor.locator('.dbg-line').first();
  await Promise.race([ask.waitFor({ timeout: 60000 }), point.waitFor({ timeout: 60000 })]);
  if (await ask.count()) {
    await shot(page, `debug-ask-${name}`);
    await button(page, 'Download and Debug').click();
  }
  await until(async () => await point.count(), 'stopped', 500000);
  await d.stop(line);
}

test('Go：从测试函数旁启动调试，停下看值；panic 时停在自己的代码', async (t) => {
  if (!has('go')) return t.skip('没有 Go');
  const dir = temp('调试 go');
  const write = (f, x) => (fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true }), fs.writeFileSync(path.join(dir, f), x));
  write('go.mod', 'module shop\n\ngo 1.21\n');
  write('cart/cart.go', 'package cart\n\ntype Item struct {\n\tName string\n\tQty  int\n}\n\nfunc Total(items []Item) int {\n\tsum := 0\n\tfor _, it := range items {\n\t\tsum += it.Qty\n\t}\n\treturn sum\n}\n');
  write('cart/cart_test.go', 'package cart\n\nimport "testing"\n\nfunc TestTotal(t *testing.T) {\n\tif got := Total([]Item{{"cup", 2}, {"pot", 3}}); got != 5 {\n\t\tt.Fatal(got)\n\t}\n}\n');
  write('main.go', 'package main\n\nimport "fmt"\n\nfunc main() {\n\tvar list []int\n\tfmt.Println("start")\n\tfmt.Println(list[len(list)+2])\n}\n');
  const { id } = await env().rpc('project.open', { path: dir });
  await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'shop', type: 'go', package: '.' } });
  const { exceptions } = await env().rpc('debug.points', { project: id });
  await open(async (page) => {
    const d = await start(page, dir, 'cart/cart.go');
    await d.gutter(11);
    await until(async () => (await env().rpc('debug.points', { project: id })).breakpoints.length === 1, 'set');
    await d.show('cart/cart_test.go');
    await page.locator('.run-gutter').first().click();
    await page.getByRole('menuitem', { name: 'Debug “TestTotal”' }).click();
    await stopped(page, d, 'Delve', 11);
    await d.value('it').getByText('{Name: "cup", Qty: 2}').waitFor();
    await d.value('sum').getByText('0', { exact: true }).waitFor();
    await d.win.getByRole('option', { name: /Total:11, cart/ }).waitFor();
    await d.editor.locator('.dbg-inline', { hasText: 'sum: 0' }).first().waitFor();
    await shot(page, 'debug-go');
    await d.gutter(11);
    await until(async () => !(await env().rpc('debug.points', { project: id })).breakpoints.length, 'removed');
    await action(page, 'debug.resume');
    await d.win.getByRole('tab', { name: 'Console' }).click();
    await d.win.getByText('--- PASS: TestTotal').waitFor({ timeout: 15000 });

    await env().rpc('debug.setException', { project: id, item: { ...exceptions[0], enabled: true } });
    await d.show('main.go');
    await d.line(1).click();
    // 刚才从行号旁调试的测试成了当前配置，换回来。
    await page.locator('[data-run-widget] button.widget', { hasText: 'TestTotal' }).click();
    await page.getByRole('menuitem', { name: 'shop' }).or(page.getByRole('menuitemcheckbox', { name: 'shop' })).first().click();
    await debug(page);
    await d.stop(8);
    await d.win.getByText('index out of range [2] with length 0').first().waitFor();
    await shot(page, 'debug-go-panic');
    await action(page, 'debug.resume');
  });
  await env().rpc('project.close', { project: id });
});

test('Rust：停下看枚举与字符串，改值，宏所在的行只停一次', async (t) => {
  if (!has('cargo')) return t.skip('没有 Rust');
  const dir = temp('调试 rs');
  const write = (f, x) => (fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true }), fs.writeFileSync(path.join(dir, f), x));
  write('Cargo.toml', '[package]\nname = "shop"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n');
  write('src/main.rs', '#[derive(Debug)]\nenum Pay {\n    Card { last: u16 },\n    Cash,\n}\n\nstruct Item<\'a> {\n    name: &\'a str,\n    qty: u32,\n}\n\nfn main() {\n    let items = [Item { name: "茶杯", qty: 2 }, Item { name: "pot", qty: 3 }];\n    let pay = [Pay::Card { last: 1234 }, Pay::Cash];\n    let mut sum = 0;\n    for it in &items {\n        sum += it.qty;\n    }\n    println!("total {sum} {} {pay:?}", items[0].name);\n    println!("end");\n}\n');
  // Rust 端的用例下载过就直接用；流水线上没有，走一遍询问与下载。
  const cache = path.resolve('target/tmp/codelldb');
  if (fs.existsSync(cache) && fs.readdirSync(cache).some((n) => /^\d+\.\d+\.\d+$/.test(n))) {
    fs.mkdirSync(path.join(env().dir, 'data/tools'), { recursive: true });
    fs.symlinkSync(cache, path.join(env().dir, 'data/tools/codelldb'), 'junction');
  }
  const { id } = await env().rpc('project.open', { path: dir });
  await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'shop', type: 'cargo' } });
  await open(async (page) => {
    const d = await start(page, dir, 'src/main.rs');
    await d.gutter(17);
    await d.gutter(19);
    await until(async () => (await env().rpc('debug.points', { project: id })).breakpoints.length === 2, 'set');
    await d.line(1).click();
    await debug(page);
    await stopped(page, d, 'CodeLLDB', 17);
    await d.value('sum').getByText('0', { exact: true }).waitFor();
    await d.value('it').dblclick();
    await d.value('name').getByText('"茶杯"').waitFor();
    await d.value('pay').getByText('{Card{last:1234}, Cash}').waitFor();
    await d.editor.locator('.dbg-inline', { hasText: 'sum: 0' }).first().waitFor();
    await d.win.getByRole('option', { name: /main:17, shop/ }).waitFor();
    await d.value('sum').click();
    await page.keyboard.press('F2');
    await dialog(page).locator('input').fill('it.qty * 10');
    await page.keyboard.press('Enter');
    await d.value('sum').getByText('20', { exact: true }).waitFor();
    await shot(page, 'debug-rust');
    // 删掉断点马上继续，不能又停在这一行。
    await d.line(17).click();
    await page.keyboard.press(mac ? 'Meta+F8' : 'Control+F8');
    await page.keyboard.press('F9');
    await d.stop(19);
    const seq = (await env().rpc('debug.sessions', { project: id }))[0].stop.seq;
    await d.win.getByRole('tab', { name: 'Console' }).click();
    await action(page, 'debug.resume');
    await d.win.getByText('total 25 茶杯 [Card { last: 1234 }, Cash]').waitFor({ timeout: 15000 });
    await d.win.getByText('end', { exact: true }).waitFor({ timeout: 15000 });
    assert.equal(seq, 2);
  });
  await env().rpc('project.close', { project: id });
});
