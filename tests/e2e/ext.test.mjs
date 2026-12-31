// 由清单说明的语言和框架：认出工程、陌生的 SDK 先问、选设备、运行中的按钮、测试结果。用一份会回显的假 SDK。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { debug, start } from './debug-lib.mjs';
import { action, button, dialog, env, open as openPage, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const FAKE = `
const fs = require('fs'), path = require('path');
const a = process.argv.slice(2);
if (a[0] === 'devices') {
  console.error('Mirror in use');
  console.log(JSON.stringify([{ id: 'windows', name: 'Windows', targetPlatform: 'windows-x64' }, { id: 'phone-1', name: 'Pixel 9', targetPlatform: 'android-arm64' }]));
} else if (a[0] === 'test') {
  const sample = fs.readFileSync(process.env.SAMPLE, 'utf8'), root = process.cwd().replace(/\\\\/g, '/');
  fs.writeFileSync(a[2].slice(5), sample.replaceAll('@ROOT@', root).replaceAll('@URL@', encodeURI(root)));
  console.log('ARGS ' + JSON.stringify(a.slice(3)));
  console.log('test\\\\cart_test.dart 3:7        main.<fn>.<fn>');
  process.exit(1);
} else {
  console.log('ARGS ' + JSON.stringify(a));
  setTimeout(() => console.log('Flutter run key commands.'), 400);
  if (a.includes('--start-paused')) {
    const s = require('http').createServer((q, r) => (console.log('GOT ' + q.url), r.end())).listen(0, '127.0.0.1', () => console.log('A Dart VM Service on Pixel 9 is available at: http://127.0.0.1:' + s.address().port + '/x=/'));
  }
  process.stdin.on('data', (d) => {
    const k = d.toString().trim();
    console.log('KEY ' + k + ' ' + fs.readFileSync('lib/main.dart', 'utf8').split('\\n')[0]);
    if (k === 'q') process.exit(0);
  });
}
`;
const write = (dir, list) => {
  for (const [p, t] of Object.entries(list)) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), t);
  }
};
const sdk = (at) => ({
  [`${at}/bin/fake.js`]: FAKE,
  [`${at}/bin/flutter.bat`]: '@node "%~dp0fake.js" %*\r\n',
  [`${at}/bin/flutter`]: '#!/bin/sh\nexec node "$(dirname "$0")/fake.js" "$@"\n',
  [`${at}/packages/flutter_tools/x`]: '',
  [`${at}/bin/cache/flutter.version.json`]: '{"frameworkVersion":"3.50.4","channel":"stable"}',
});
// 调试适配器与后端的用例共用一份。Windows 上清单写的是 dart.exe：换成 Node，它会去运行工作目录里的 debug_adapter.js。
const ADAPTER = fs.readFileSync(new URL('../../crates/core/tests/data/debug-adapter.js', import.meta.url), 'utf8');
function addDebugger(dir) {
  const app = path.join(dir, 'apps/shop'), bin = path.join(app, '.fvm/flutter_sdk/bin/cache/dart-sdk/bin');
  fs.mkdirSync(bin, { recursive: true });
  if (process.platform === 'win32') {
    fs.copyFileSync(process.execPath, path.join(bin, 'dart.exe'));
    fs.writeFileSync(path.join(app, 'debug_adapter.js'), ADAPTER);
  } else {
    fs.writeFileSync(path.join(bin, 'adapter.js'), ADAPTER);
    fs.writeFileSync(path.join(bin, 'dart'), '#!/bin/sh\nexec node "$(dirname "$0")/adapter.js" "$@"\n', { mode: 0o755 });
  }
}
const APP = 'name: shop\ndependencies:\n  flutter:\n    sdk: flutter\n';
// 行号与样例 dart-tests.json 对得上。
const TESTS = `import 'package:flutter_test/flutter_test.dart';

int add(int a, int b) => a + b;

void main() {
  group('cart', () {
    test('adds one item', () => expect(add(1, 1), 2));
    test('adds "two" 100% items', () => expect(add(1, 2), 3));
    test('is wrong', () {
      expect(add(1, 1), 3);
    });
  });
}
`;
/** 选择框里的一项。 */
const option = (page, text) => page.locator('.plist-text:visible').filter({ hasText: text }).last();

async function withApp(name, extra, fn) {
  const dir = temp(name);
  write(dir, { 'apps/shop/pubspec.yaml': APP, 'apps/shop/lib/main.dart': '// first\nvoid main() {}\n', 'apps/shop/test/cart_test.dart': TESTS, ...sdk('apps/shop/.fvm/flutter_sdk'), ...extra });
  if (process.platform !== 'win32') fs.chmodSync(path.join(dir, 'apps/shop/.fvm/flutter_sdk/bin/flutter'), 0o755);
  const { id } = await env().rpc('project.open', { path: dir });
  await openPage(async (page) => {
    await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
    await page.locator('.shell').waitFor();
    await action(page, 'toolWindow.run');
    const row = (t) => page.locator('.run-side').getByRole('treeitem').filter({ hasText: t }).first();
    const pane = page.locator('.run-pane:not([hidden])');
    const text = async () => (await pane.locator('.cm-content').innerText()).replace(/\u200b/g, '');
    await fn({ page, dir, id, row, pane, text });
  });
  for (const s of (await env().rpc('run.list', { project: id })).sessions) await env().rpc('run.stop', { session: s.id, force: true });
  await env().rpc('project.close', { project: id });
}
const openFile = (page, dir, file) => page.evaluate(async ([root, path]) => (await import('/src/services.ts')).services.openFile({ ref: { kind: 'worktree', root, path } }), [dir, file]);

test('陌生的 SDK 先问，选设备，热重载前先保存，停止时自己退出', () =>
  withApp('ext 运行', {}, async ({ page, dir, id, row, pane, text }) => {
    await row('shop').waitFor({ timeout: 15000 });
    assert.match(await row('shop').innerText(), /lib\/main\.dart/);
    await row('shop').dblclick();
    // 说清楚在哪里；取消就什么都不运行。
    await dialog(page).getByText('flutter_sdk').waitFor();
    await shot(page, 'ext-sdk');
    await button(page, 'Cancel').click();
    assert.equal((await env().rpc('run.list', { project: id })).sessions.length, 0);
    await row('shop').dblclick();
    await button(page, 'Run It').click();
    await page.getByText('Device for “shop”').waitFor({ timeout: 15000 });
    await shot(page, 'ext-device');
    await option(page, 'Pixel 9').click();
    const head = pane.locator('.run-head');
    await head.locator('.run-choice').getByText('Pixel 9').waitFor({ timeout: 15000 });
    await until(async () => /ARGS \["run","-d","phone-1"\]/.test(await text()), 'args', 15000);
    // 没准备好之前按钮点不动。
    const reload = head.getByRole('button', { name: 'Hot Reload' });
    await until(async () => (await reload.isEnabled()), 'ready', 15000);

    await openFile(page, dir, 'apps/shop/lib/main.dart');
    const editor = page.locator('[data-editor-active] .cm-content');
    await editor.click();
    await page.keyboard.press('Control+Home');
    await page.keyboard.type('// edited ');
    await reload.click();
    await until(async () => (await text()).includes('KEY r // edited // first'), 'saved before reload', 10000);
    await head.getByRole('button', { name: 'Hot Restart' }).click();
    await until(async () => (await text()).includes('KEY R '), 'restart', 10000);
    await shot(page, 'ext-running');
    await head.getByRole('button', { name: 'Stop' }).click();
    await until(async () => (await text()).includes('KEY q '), 'asked to quit', 10000);
    await pane.getByText('Process finished with exit code 0').waitFor({ timeout: 10000 });

    // 设备只问一次，记在本机，不写进配置；换设备在标题栏上点。
    await head.getByRole('button', { name: 'Run', exact: true }).click();
    await until(async () => (await text()).includes('key commands'), 'again', 15000);
    const { configs } = await env().rpc('run.list', { project: id });
    assert.deepEqual(configs.map(({ id: _, ...c }) => c), [{ name: 'shop', type: 'flutter', cwd: 'apps/shop', temporary: true, shared: false }]);
    await head.locator('.run-choice').getByText('Pixel 9').click();
    await option(page, 'Windows').click();
    await page.getByRole('button', { name: 'Rerun' }).last().waitFor();
  }));

test('断点调试：行号旁加断点，停下看变量，单步，停着时照样能热重载', () => {
  const code = ['// first', 'void main() {', ...Array.from({ length: 30 }, (_, i) => `  long.add(${i + 3});`), '}', ''].join('\n');
  return withApp('ext 调试', { 'apps/shop/lib/main.dart': code }, async ({ page, dir, id, row, text }) => {
    addDebugger(dir);
    await row('shop').waitFor({ timeout: 15000 });
    const d = await start(page, dir, 'apps/shop/lib/main.dart');
    await d.gutter(10);
    await until(async () => (await env().rpc('debug.points', { project: id })).breakpoints.length === 1, 'set');
    await env().rpc('sdk.approve', { path: path.join(dir, 'apps/shop/.fvm/flutter_sdk') });
    await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'shop', type: 'flutter', cwd: 'apps/shop' } });
    await page.locator('[data-run-widget]').getByText('shop').first().waitFor();
    await d.line(1).click();
    await debug(page);
    await option(page, 'Pixel 9').click();
    await d.stop(10);
    await d.value('long').getByText('"abc…"').waitFor();
    await d.win.getByText('Globals').or(d.win.getByText('globals')).first().waitFor();
    await d.win.getByRole('option', { name: /asynchronous gap/ }).waitFor();
    await shot(page, 'ext-debug');
    await action(page, 'debug.stepOver');
    await d.stop(11);
    // 停着时热重载、停止都用应用自己的办法。
    const [s] = (await env().rpc('run.list', { project: id })).sessions;
    const said = async () => (await env().rpc('run.read', { session: s.id, from: 0 })).chunks.map((c) => c.text).join('');
    await page.getByRole('button', { name: 'Hot Reload' }).first().click();
    await until(async () => (await said()).includes('KEY r '), 'reloaded', 10000);
    await d.gutter(20);
    await action(page, 'debug.resume');
    await d.stop(20);
    await env().rpc('run.stop', { session: s.id });
    await until(async () => (await env().rpc('run.list', { project: id })).sessions[0].exitCode === 0, 'left by itself', 10000);
    assert.match(await said(), /KEY q /);
  });
});

test('测试：行号旁运行，失败的点开到那一行，只重跑失败的', () => {
  const sample = path.resolve('crates/core/tests/data/dart-tests.json');
  return withApp('ext 测试', {}, async ({ page, dir, id, pane, text }) => {
    await env().rpc('sdk.approve', { path: path.join(dir, 'apps', 'shop', '.fvm', 'flutter_sdk') });
    await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'all', type: 'flutterTest', cwd: 'apps/shop', env: { SAMPLE: sample } } });
    await openFile(page, dir, 'apps/shop/test/cart_test.dart');
    await until(async () => (await page.locator('.run-gutter').count()) === 5, 'gutter', 10000);
    await page.locator('.run-gutter').nth(2).click();
    await page.getByRole('menuitem', { name: 'Run “adds one item”' }).waitFor();
    await page.keyboard.press('Escape');

    await page.evaluate(async () => {
      const { start, useRuns } = await import('/src/features/run/store.ts');
      return start({ id: useRuns.getState().configs.find((c) => c.name === 'all').id });
    });
    await pane.locator('.tests-bar').getByText('3 of 8 failed').waitFor({ timeout: 20000 });
    const item = (n) => pane.locator('.tests').getByRole('treeitem').filter({ has: page.getByText(n, { exact: true }) });
    await item('cart is wrong').click();
    await pane.locator('.run-detail').getByText('Expected: <3>').first().waitFor();
    await shot(page, 'ext-tests');
    await item('cart is wrong').dblclick();
    await page.locator('.statusbar').getByText('9:5').waitFor();
    await pane.getByRole('button', { name: 'Rerun Failed' }).click();
    await until(async () => (await text().catch(() => '')).includes('"--name","cart is wrong$|throws$"'), 'rerun', 20000);
  });
});

test('新建时把用得上的类型放在前面，设备可以在表单里选；不认识的类型只能看', () =>
  withApp('ext 表单', { '.peekide/launch.json': JSON.stringify({ version: 1, configurations: [{ name: 'later', type: 'someone.zig/run', target: 'src/main.zig' }] }) }, async ({ page, dir, id }) => {
    await env().rpc('sdk.approve', { path: path.join(dir, 'apps', 'shop', '.fvm', 'flutter_sdk') });
    await page.locator('.run-side').getByRole('button', { name: 'New Configuration…' }).click();
    const d = dialog(page);
    await d.getByText('New configuration…').click();
    assert.deepEqual((await page.getByRole('menuitem').allInnerTexts()).slice(0, 2).map((t) => t.trim()), ['Flutter', 'Flutter Test']);
    await page.getByRole('menuitem', { name: 'Flutter', exact: true }).click();
    await d.getByLabel('Name:').fill('phone');
    await d.getByLabel('Working directory:').fill('apps/shop');
    await d.getByRole('button', { name: 'More options' }).click();
    await d.getByRole('button', { name: 'Choose…' }).click();
    await option(page, 'Pixel 9').click();
    assert.equal(await d.getByLabel('Always use device:').inputValue(), 'phone-1');
    await shot(page, 'ext-form');
    // 别的版本写下的：说明不认识，改名保存后内容还在。
    await d.getByRole('treeitem').filter({ hasText: 'later' }).click();
    await d.getByText('This version does not know the type').waitFor();
    await shot(page, 'ext-unknown');
    await d.getByLabel('Name:').fill('kept');
    await d.getByRole('button', { name: 'OK' }).click();
    await until(async () => (await env().rpc('run.list', { project: id })).configs.length === 2 && (await env().rpc('run.list', { project: id })).configs.some((c) => c.name === 'kept'), 'saved');
    const { configs } = await env().rpc('run.list', { project: id });
    assert.deepEqual(configs.map(({ id: _, ...c }) => c), [
      { name: 'phone', type: 'flutter', cwd: 'apps/shop', device: 'phone-1', shared: false },
      { name: 'kept', type: 'someone.zig/run', target: 'src/main.zig', shared: true },
    ]);
  }));

test('关掉用不着的语言：新建配置时不再出现，已有的配置运行时可以就地打开', () =>
  withApp('ext 语言', { 'svc/go.mod': 'module svc\n\ngo 1.21\n', 'svc/main.go': 'package main\n\nfunc main() {}\n' }, async ({ page, id, row }) => {
    await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'server', type: 'go', package: '.', cwd: 'svc' } });
    await row('server').waitFor({ timeout: 15000 });
    const settings = async () => {
      await page.evaluate(async () => void (await import('/src/services.ts')).services.openSettings('languages'));
      await dialog(page).getByText('Turn off the languages you do not use').waitFor();
    };
    const types = async () => {
      await action(page, 'run.edit');
      await dialog(page).getByRole('button', { name: 'New Configuration' }).click();
      const list = await page.getByRole('menuitem').allInnerTexts();
      await page.keyboard.press('Escape');
      await button(page, 'Cancel').click();
      return list.map((t) => t.trim());
    };
    // 项目用得上的排在前面。
    assert.deepEqual((await types()).slice(0, 3), ['Flutter', 'Flutter Test', 'Go']);
    await settings();
    await shot(page, 'languages');
    await dialog(page).getByRole('checkbox', { name: 'Go', exact: true }).click();
    await until(async () => (await env().rpc('app.settings', {})).languages.off.includes('go'), 'off');
    await dialog(page).getByRole('checkbox', { name: 'Flutter' }).click();
    await until(async () => (await env().rpc('app.settings', {})).languages.off.length === 2, 'both off');
    await button(page, 'Cancel').click();
    const left = await types();
    assert.ok(!left.includes('Go') && !left.includes('Flutter') && left.includes('Python'), String(left));
    await row('server').dblclick();
    await dialog(page).getByText('which you turned off in Settings').waitFor();
    await shot(page, 'language-off');
    await button(page, 'Cancel').click();
    await env().rpc('lang.turn', { language: 'go', on: true });
    await env().rpc('lang.turn', { language: 'peekide.flutter', on: true });
  }));
