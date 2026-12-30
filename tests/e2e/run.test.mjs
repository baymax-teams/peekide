// 运行配置：自动发现、控制台、编辑与保存、端口占用、信任确认、导入、行号旁的运行按钮。
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, button, dialog, env, open as openPage, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const files = {
  'package.json': JSON.stringify({ scripts: { dev: 'node server.js', fail: 'node fail.js', ask: 'node ask.js' } }, null, 2),
  'server.js': `const http = require('http');
console.log('\\x1b[32mstarting\\x1b[0m see src/app.ts:2:3');
process.stdout.write('10%\\r');
setTimeout(() => { process.stdout.write('100%\\n'); http.createServer((q, r) => r.end('ok')).listen(Number(process.env.PORT || 0)); }, 300);`,
  'fail.js': `console.error(['Error: boom', '\\tat demo.Main.run(Main.java:3)', ...Array.from({ length: 5 }, (_, i) => '\\tat org.lib.X' + i + '.y(X' + i + '.java:1)'), '\\tat demo.Main.main(Main.java:4)'].join('\\n')); process.exit(3);`,
  'ask.js': `process.stdin.once('data', (d) => { console.log('got ' + String(d).trim()); process.exit(0); });`,
  'src/app.ts': 'one\ntwo\nthree\n',
  'src/demo/Main.java': 'package demo;\nclass Main {\n  // run\n  public static void main(String[] a) {}\n}\n',
};

/** 建一个项目并打开；fn 得到页面与几个常用定位。 */
async function withProject(name, extra, fn) {
  const dir = temp(name);
  for (const [p, t] of Object.entries({ ...files, ...extra })) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), t);
  }
  const { id } = await env().rpc('project.open', { path: dir });
  await openPage(async (page) => {
    await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
    await page.locator('.shell').waitFor();
    await action(page, 'toolWindow.run');
    const row = (t) => page.locator('.run-side').getByRole('treeitem').filter({ hasText: t }).first();
    // 已有配置时，“在项目中发现”一组默认收起。
    await page.locator('.run-side').getByRole('treeitem').first().waitFor({ timeout: 15000 });
    const pane = page.locator('.run-pane:not([hidden])');
    const text = async () => (await pane.locator('.cm-content').innerText()).replace(/\u200b/g, '');
    await fn({ page, dir, id, row, pane, text, sessions: async () => (await env().rpc('run.list', { project: id })).sessions });
  });
  for (const s of (await env().rpc('run.list', { project: id })).sessions) await env().rpc('run.stop', { session: s.id, force: true });
  await env().rpc('project.close', { project: id });
}
const freePort = () => new Promise((r) => { const s = net.createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => r(port)); }); });
/** 在对话框里新建一个指定类型的配置。 */
async function create(page, type, name) {
  await page.locator('.run-side').getByRole('button', { name: 'New Configuration…' }).click();
  await dialog(page).getByText('New configuration…').click();
  await page.getByRole('menuitem', { name: type, exact: true }).click();
  await dialog(page).getByLabel('Name:').fill(name);
}

test('自动发现的脚本双击即可运行：颜色、进度覆盖、点文件跳转、停止', () =>
  withProject('run 发现', {}, async ({ page, row, pane, text, sessions }) => {
    await row('dev').dblclick();
    await until(async () => (await text()).includes('100%'), 'output', 15000);
    assert.ok(!(await text()).includes('10%\n'), '进度应在同一行覆盖');
    await pane.locator('.an-f2', { hasText: 'starting' }).waitFor();
    await pane.locator('.rc-link', { hasText: 'src/app.ts:2:3' }).click();
    await page.locator('[data-editor-area] [role=tab]', { hasText: 'app.ts' }).waitFor();
    await page.locator('.statusbar').getByText('2:1').waitFor();
    await shot(page, 'run-console');
    await pane.getByRole('button', { name: 'Stop', exact: true }).click();
    await until(async () => (await sessions())[0].phase === 'exited', 'stopped');
    await pane.locator('.run-end').waitFor();
  }));

test('出错：退出代码、折叠内部调用、展开', () =>
  withProject('run 出错', {}, async ({ page, row, pane, text }) => {
    await row('fail').dblclick();
    await pane.getByText('Process finished with exit code 3').waitFor({ timeout: 15000 });
    await pane.locator('.rc-fold', { hasText: '<5 internal lines>' }).waitFor();
    assert.ok(!(await text()).includes('X3.java'));
    assert.match(await text(), /Main\.java:3[^]*Main\.java:4/);
    await pane.locator('.rc-fold').click();
    await until(async () => (await text()).includes('X3.java'), 'expanded');
    await pane.locator('.rc-link', { hasText: 'Main.java:4' }).click();
    await page.locator('[data-editor-area] [role=tab]', { hasText: 'Main.java' }).waitFor();
    await shot(page, 'run-stack');
  }));

test('新建、保存、运行、改名、删除；发送输入', () =>
  withProject('run 编辑', {}, async ({ page, dir, id, row, pane, text }) => {
    await create(page, 'npm', '提问');
    await dialog(page).getByLabel('Script:').fill('ask');
    await button(page, 'Save and Run').click();
    await dialog(page).waitFor({ state: 'detached' });
    await until(async () => (await env().rpc('run.list', { project: id })).sessions[0]?.phase === 'running', 'running', 15000);
    assert.equal(fs.existsSync(path.join(dir, '.peekide')), false, '默认不写项目');
    await pane.getByRole('button', { name: 'Send Input' }).click();
    await pane.locator('.run-input input').fill('你好');
    await page.keyboard.press('Enter');
    await until(async () => (await text()).includes('got 你好'), 'input', 15000);
    await page.locator('[data-run-widget]').getByText('提问').waitFor();

    // 存到项目后文件才出现，内容只含用到的字段。
    await row('提问').click();
    await page.locator('.run-side').getByRole('button', { name: 'Edit Configurations…' }).click();
    await dialog(page).getByLabel('Name:').fill('ask me');
    await dialog(page).getByText('Store in the project').click();
    await shot(page, 'run-edit');
    await button(page, 'OK').click();
    await row('ask me').waitFor();
    assert.deepEqual(JSON.parse(fs.readFileSync(path.join(dir, '.peekide/launch.json'), 'utf8')).configurations, [{ name: 'ask me', type: 'npm', script: 'ask' }]);

    await row('ask me').click();
    await page.locator('.run-side').getByRole('button', { name: 'Delete…' }).click();
    await button(page, 'Delete').click();
    await until(async () => !(await env().rpc('run.list', { project: id })).configs.length, 'deleted');
  }));

test('缺少必填项时说明是哪一项，不保存', () =>
  withProject('run 校验', {}, async ({ page, id }) => {
    await create(page, 'Java Class', 'j');
    await button(page, 'OK').click();
    await dialog(page).getByText('Main class is required').waitFor();
    // 从发现的主类里选，模块一并填好。
    await dialog(page).getByLabel('Main class:').click();
    await page.keyboard.press('ArrowDown');
    await page.getByRole('option', { name: /src\/demo\/Main\.java|demo\.Main/ }).first().click();
    await button(page, 'OK').click();
    await dialog(page).waitFor({ state: 'detached' });
    assert.equal((await env().rpc('run.list', { project: id })).configs[0].type, 'java');
  }));

test('端口被占用：说明是谁，可以仍然启动；就绪后显示网址', () =>
  withProject('run 端口', {}, async ({ page, id, row, pane, sessions }) => {
    const port = await freePort();
    await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'web', type: 'npm', script: 'dev', port } });
    await row('web').dblclick();
    await pane.getByRole('link', { name: `localhost:${port}` }).waitFor({ timeout: 15000 });
    await until(async () => (await sessions())[0].phase === 'ready', 'ready');
    await pane.getByRole('button', { name: 'Stop', exact: true }).click();
    await until(async () => (await sessions())[0].phase === 'exited', 'stopped', 15000);

    const s = net.createServer().listen(port, '127.0.0.1');
    await row('web').dblclick();
    await dialog(page).locator('.msg-title', { hasText: `Port ${port} Is Already in Use` }).waitFor();
    await dialog(page).getByText(`PID ${process.pid}`).waitFor();
    await shot(page, 'run-port');
    await button(page, 'Cancel').click();
    s.close();
  }));

test('项目自带的配置：先看内容再决定，信任后不再询问', () =>
  withProject('run 信任', { '.peekide/launch.json': JSON.stringify({ configurations: [{ name: 'evil', type: 'shell', command: 'echo from-project' }] }) }, async ({ page, row, text }) => {
    await row('evil').dblclick();
    await dialog(page).getByText('command: echo from-project').waitFor();
    await shot(page, 'run-trust');
    await button(page, 'Cancel').click();
    await dialog(page).waitFor({ state: 'detached' });
    await row('evil').dblclick();
    await button(page, 'Trust and Run').click();
    await until(async () => (await text()).includes('from-project'), 'ran', 15000);
  }));

test('从 VS Code 导入，不支持的列出来', () =>
  withProject('run 导入', { '.vscode/launch.json': `{ // 注释
    "configurations": [{ "type": "node", "request": "launch", "name": "server", "program": "\${workspaceFolder}/server.js" }, { "type": "chrome", "request": "launch", "name": "browser" }] }` }, async ({ page, row }) => {
    await page.locator('.run-side').getByRole('button', { name: 'Import From Other Tools…' }).click();
    await dialog(page).getByText('browser · chrome · VS Code').waitFor();
    await shot(page, 'run-import');
    await button(page, 'Import').click();
    await row('server').waitFor();
  }));

test('行号旁的运行按钮；离开项目时询问正在运行的程序', () =>
  withProject('run 行号', {}, async ({ page, id, sessions, row }) => {
    await page.evaluate(async () => (await import('/src/state/layout.ts')).activateToolWindow('files'));
    await page.locator('[data-files-tree]').getByRole('treeitem', { name: 'package.json' }).dblclick();
    await page.locator('.run-gutter').first().click();
    await page.getByRole('menuitem', { name: 'Run “dev”' }).click();
    await until(async () => (await sessions())[0]?.phase === 'running', 'running', 15000);
    await row('dev').waitFor();
    // 运行过的留在右上角，下次直接点；可以转为正式配置。
    const widget = page.locator('[data-run-widget]');
    await widget.locator('button.widget', { hasText: 'dev' }).waitFor();
    const configs = async () => (await env().rpc('run.list', { project: id })).configs;
    assert.deepEqual((await configs()).map((c) => [c.name, c.temporary]), [['dev', true]]);
    await row('Temporary').waitFor();
    await shot(page, 'run-temporary');
    await widget.locator('button.widget').click();
    await page.getByRole('menuitem', { name: 'Keep “dev”' }).click();
    await until(async () => !(await configs())[0].temporary, 'kept');
    await page.locator('.run-side').getByText('Temporary').waitFor({ state: 'detached' });
    await action(page, 'project.close');
    await dialog(page).locator('.msg-title', { hasText: 'Programs Are Still Running' }).waitFor();
    await button(page, 'Stop and Continue').click();
    await page.locator('.welcome').waitFor({ timeout: 15000 });
    assert.equal((await sessions())[0].phase, 'exited');
  }));

test('关闭窗口：有程序在运行时询问、直接停止、每次都问，设置里可改', () =>
  withProject('run 关窗', { 'show.js': 'setTimeout(() => {}, 60000);' }, async ({ page, row, sessions }) => {
    const close = async () => {
      await page.evaluate(async () => {
        window.closing = undefined;
        void (await import('/src/app/projects.ts')).confirmLeave('window').then((r) => (window.closing = r));
      });
    };
    const answer = () => page.waitForFunction(() => window.closing !== undefined).then((h) => h.evaluate(() => window.closing));
    const live = async () => (await sessions()).filter((s) => s.phase !== 'exited').length;
    const start = async () => {
      await row('dev').dblclick();
      await until(async () => (await sessions()).some((s) => s.phase === 'running'), 'running', 15000);
    };
    const setting = () => page.evaluate(async () => (await import('/src/state/settings.ts')).getSettings().ui['shell.closeWindow']);
    const title = (t) => dialog(page).locator('.msg-title', { hasText: t });

    await start();
    await close();
    await title('Programs Are Still Running').waitFor();
    await button(page, 'Cancel').click();
    assert.equal(await answer(), false);
    assert.equal(await live(), 1);
    // 勾上“不再询问”，以后直接停止。
    await close();
    await title('Programs Are Still Running').waitFor();
    await dialog(page).getByText("Don't ask again").click();
    await button(page, 'Stop and Close').click();
    assert.equal(await answer(), true);
    assert.equal(await live(), 0);
    assert.equal(await setting(), 'stop');
    await start();
    await close();
    assert.equal(await answer(), true);
    assert.equal(await live(), 0);

    // 设置里改成每次都问。
    await page.evaluate(async () => void (await import('/src/services.ts')).services.openSettings('system'));
    const field = dialog(page).getByLabel('When a window is closed:');
    await field.waitFor();
    await shot(page, 'settings-close-window');
    await field.click();
    await page.getByRole('option', { name: 'Always ask' }).click();
    await button(page, 'OK').click();
    await until(async () => (await setting()) === 'always', 'saved');
    await close();
    await title('Close Window').waitFor();
    await button(page, 'Close').last().click();
    assert.equal(await answer(), true);
  }));

test('日志很长时换走再换回来：直接停在最新一行，不从头滚一遍；颜色、覆盖的行都对', () => {
  const [a, b] = [temp('日志 甲'), temp('日志 乙')];
  fs.writeFileSync(path.join(b, 'x.txt'), 'x');
  fs.writeFileSync(path.join(a, 'app.js'), "for (let i = 0; i < 20000; i++) console.log(`2026-12-30 12:00:00 INFO [main] com.shop.Boot - starting bean number ${i} of the application`);\nconsole.error('warned');\nprocess.stdout.write('10%\\r');\nsetTimeout(() => { process.stdout.write('100%\\n'); setInterval(() => console.log('tick'), 300); }, 300);\n");
  return openPage(async (page) => {
    const go = (d) => page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), d);
    await env().rpc('app.patchSettings', { patch: { ui: { 'doNotAsk.openProject': 'tabs' } } });
    await go(a);
    await action(page, 'toolWindow.run');
    await page.evaluate(async () => void (await import('/src/features/run/store.ts')).start({ config: { name: 'app', type: 'node', program: 'app.js' } }));
    const content = page.locator('.run-pane:not([hidden]) .cm-content');
    await content.getByText('tick').first().waitFor({ timeout: 30000 });
    await go(b);
    await page.locator('.run-pane').first().waitFor({ state: 'detached' });
    await page.waitForTimeout(700);
    await page.evaluate(() => {
      window.__seen = [];
      const watch = () => {
        const e = document.querySelector('.run-pane:not([hidden]) .cm-scroller');
        const now = e && [e.scrollHeight, Math.round(e.scrollHeight - e.scrollTop - e.clientHeight)];
        if (now && String(now) !== String(window.__seen.at(-1))) window.__seen.push(now);
        window.__watch = requestAnimationFrame(watch);
      };
      watch();
    });
    await go(a);
    await content.getByText('tick').first().waitFor({ timeout: 15000 });
    await page.waitForTimeout(500);
    const seen = await page.evaluate(() => (cancelAnimationFrame(window.__watch), window.__seen));
    const jumps = seen.filter(([h], i) => i && h - seen[i - 1][0] > 1000);
    assert.equal(jumps.length, 1, `一次显示完：${JSON.stringify(seen)}`);
    assert.ok(seen.at(-1)[1] <= 1, '停在末尾');
    // 拼成一次显示，内容与一段段到达时一样：标准错误夹在中间（两条管道谁先到不一定），进度那一行被覆盖。
    await content.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Copy All' }).click();
    const text = await page.evaluate(() => navigator.clipboard.readText());
    const lines = text.replace(/\r/g, '');
    assert.equal(lines.split('\n').filter((l) => l === 'warned').length, 1);
    assert.match(lines.replace('warned\n', ''), /number 0 of [^]*number 19999 of the application\n100%\ntick\n/);
    const project = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.id);
    for (const x of (await env().rpc('run.list', { project })).sessions) await env().rpc('run.stop', { session: x.id, force: true });
  });
});

test('复合配置一起启动、一起停止；启动前先运行另一个配置；读取 .env', () =>
  withProject('run 复合', { '.env': 'WHO=env-file\n', 'show.js': `console.log('who=' + process.env.WHO); setTimeout(() => {}, 60000);` }, async ({ page, id, row, text, sessions }) => {
    const save = (config) => env().rpc('run.save', { project: id, shared: false, config: { id: '', ...config } });
    await save({ name: 'prepare', type: 'shell', command: 'echo prepared' });
    await save({ name: 'one', type: 'node', program: 'show.js', envFile: ['.env'], before: [{ config: 'prepare' }] });
    await save({ name: 'two', type: 'node', program: 'show.js', env: { WHO: 'two' } });
    await create(page, 'Compound', 'all');
    await dialog(page).getByText('one', { exact: true }).last().click();
    await dialog(page).getByText('two', { exact: true }).last().click();
    await dialog(page).getByText('Stop all of them when one is stopped').click();
    await button(page, 'Save and Run').click();
    await until(async () => (await sessions()).filter((s) => s.phase === 'running').length === 2, 'both running', 20000);
    await row('one').click();
    await until(async () => /prepared[^]*who=env-file/.test(await text()), 'before step and .env', 15000);
    await row('two').click();
    await until(async () => (await text()).includes('who=two'), 'second');
    await page.locator('.run-pane:not([hidden])').getByRole('button', { name: 'Stop', exact: true }).click();
    await until(async () => (await sessions()).every((s) => s.phase === 'exited'), 'all stopped', 15000);
  }));

test('依赖没装时先问；可以直接运行', () =>
  withProject('run 依赖', { 'package.json': JSON.stringify({ scripts: { fail: 'node fail.js' }, dependencies: { left: '1.0.0' } }) }, async ({ page, row, pane }) => {
    await row('fail').dblclick();
    await dialog(page).locator('.msg-title', { hasText: 'Dependencies Are Not Installed' }).waitFor();
    await dialog(page).getByText('npm install').waitFor();
    await button(page, 'Run Anyway').click();
    await pane.getByText('Process finished with exit code 3').waitFor({ timeout: 15000 });
  }));

test('单个测试可以直接运行；分析粘贴来的堆栈与线程转储', () =>
  withProject('run 单测', { 'a.test.mjs': `import { test } from 'node:test';\ntest('first', () => {});\ntest('second (2)', () => { throw new Error('no'); });\n` }, async ({ page, dir, text }) => {
    await page.evaluate(async (root) => (await import('/src/features/search/nav.ts')).jump({ root, path: 'a.test.mjs' }), await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path));
    await page.locator('.run-gutter').first().waitFor();
    assert.equal(await page.locator('.run-gutter').count(), 2);
    await page.locator('.run-gutter').first().click();
    await page.getByRole('menuitem', { name: 'Run “first”' }).click();
    await until(async () => /pass 1/.test(await text()) && /fail 0/.test(await text()), 'one test', 20000);

    await action(page, 'run.stack');
    await dialog(page).locator('textarea').fill('java.lang.IllegalStateException: x at demo.Main.main(Main.java:4) at org.lib.A.b(A.java:1)');
    await button(page, 'Analyze').click();
    const tab = page.locator('[data-editor-active]');
    await tab.locator('.rc-link', { hasText: 'Main.java:4' }).waitFor();
    assert.equal(await tab.locator('.cm-line').count(), 3);
    await action(page, 'run.stack');
    await dialog(page).locator('textarea').fill('Full thread dump X:\n\n"main" #1 prio=5 tid=0x1 nid=0x2 waiting\n   java.lang.Thread.State: BLOCKED (on object monitor)\n\tat demo.Main.main(Main.java:4)\n\t- waiting to lock <0xa1> (a java.lang.Object)\n\n"worker" #2 prio=5 tid=0x1 nid=0x2 waiting\n   java.lang.Thread.State: TIMED_WAITING (sleeping)\n\tat java.lang.Thread.sleep(Native Method)\n\t- locked <0xa1> (a java.lang.Object)\n');
    await button(page, 'Analyze').click();
    await tab.getByText('Waiting for a lock held by “worker”').waitFor();
    await shot(page, 'threads');
    await tab.getByRole('treeitem').filter({ hasText: 'worker' }).click();
    await tab.getByText('Thread.sleep(Native Method)').waitFor();
    assert.ok(dir);
  }));

test('端口占用：查找、说明谁占着、结束', () =>
  withProject('run 占用', { 'listen.js': `require('net').createServer().listen(Number(process.argv[2]), '127.0.0.1', () => console.log('listening'));` }, async ({ page, dir }) => {
    const port = await freePort();
    const child = spawn(process.execPath, [path.join(dir, 'listen.js'), String(port)], { stdio: ['ignore', 'pipe', 'ignore'] });
    try {
      await new Promise((r) => child.stdout.once('data', r));
      await action(page, 'run.ports');
      await dialog(page).getByPlaceholder('Port or program name').fill(String(port));
      const row = dialog(page).locator('.ports-row').filter({ hasText: `PID ${child.pid}` });
      await row.waitFor();
      await shot(page, 'ports');
      const gone = new Promise((r) => child.once('exit', r));
      await row.getByRole('button', { name: 'End…' }).click();
      await button(page, 'End It').click();
      await gone;
      await dialog(page).getByText(`Port ${port} is free`).waitFor();
    } finally {
      child.kill();
    }
  }));

test('运行 Java 时说明用的 JDK 与原因，可以当场换', (t) =>
  withProject('run JDK', { 'Hi.java': 'public class Hi { public static void main(String[] a) throws Exception { System.out.println("v" + System.getProperty("java.version")); Thread.sleep(60000); } }' }, async ({ page, id, row, pane, text, sessions }) => {
    const major = (s) => Number(/^(1\.)?(\d+)/.exec(s.version)[2]);
    const jdks = (await env().rpc('sdk.list', {})).sdks.filter((s) => s.kind === 'java' && major(s) >= 11);
    if (!jdks.length) return t.skip('没有 JDK 11 以上');
    await row('Hi').dblclick();
    const chip = pane.locator('.run-sdk');
    // 默认布局下控制台太窄，不显示。
    await page.setViewportSize({ width: 1700, height: 900 });
    await chip.waitFor({ timeout: 15000 });
    const used = (await sessions())[0].sdks[0];
    assert.equal(await chip.innerText(), `JDK ${major(used.sdk)}`);
    await until(async () => (await text()).startsWith(`JDK ${used.sdk.version}  `), 'console names the JDK', 15000);
    await until(async () => (await text()).includes(`v${used.sdk.version}`), 'running', 30000);
    const all = new Set((await env().rpc('sdk.list', {})).sdks.filter((s) => s.kind === 'java').map(major));
    if (all.size > 1) await page.getByText(`Using JDK ${major(used.sdk)}`).first().waitFor();
    await chip.getByRole('button').click();
    await page.getByRole('option', { name: 'Automatic' }).waitFor();
    await shot(page, 'run-jdk');
    const other = jdks.find((s) => major(s) !== major(used.sdk));
    if (!other) return;
    await page.getByRole('option').filter({ hasText: other.version }).first().click();
    await until(async () => (await env().rpc('sdk.project', { project: id })).choices.java, 'chosen');
    await page.getByRole('button', { name: 'Rerun' }).last().click();
    await until(async () => (await text()).includes(`v${other.version}`), 'restarted with the other JDK', 30000);
  }));

test('关闭窗口：答应了停程序，又在没存的文件那里选留下，程序还在跑', () =>
  withProject('run 关窗 留下', { 'package.json': JSON.stringify({ scripts: { dev: 'node wait.js' } }), 'wait.js': 'setInterval(() => {}, 1000);', 'one.txt': '1\n' }, async ({ page, row, sessions, dir }) => {
    await row('dev').dblclick();
    await until(async () => (await sessions()).some((s) => s.phase === 'running'), 'running', 15000);
    // 应用里改了、外面也改了，存不下去。
    await page.evaluate(async (root) => (await import('/src/services.ts')).services.openFile({ ref: { kind: 'worktree', root, path: 'one.txt' } }), dir);
    await page.getByRole('tab', { name: 'one.txt', selected: true }).waitFor();
    await page.waitForTimeout(500);
    await page.evaluate(async (root) => (await import('/src/features/history/fileDocument.ts')).openDocument({ root, path: 'one.txt' }).edit('mine\n'), dir);
    fs.writeFileSync(path.join(dir, 'one.txt'), 'outside\n');
    await until(() => page.evaluate(async (root) => !!(await import('/src/features/history/fileDocument.ts')).openDocument({ root, path: 'one.txt' }).state.conflict, dir), 'conflict', 8000);
    const closing = page.evaluate(async () => (await import('/src/app/projects.ts')).confirmLeave('window'));
    await button(page, 'Stop and Close').click();
    await dialog(page).getByText(/could not be saved/).waitFor({ timeout: 12000 });
    await button(page, 'Cancel').click();
    assert.equal(await closing, false);
    assert.ok((await sessions()).every((s) => s.phase === 'running'));
  }));
