// SDK 设置页：用假的安装目录，不依赖本机装了什么。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { button, dialog, env, open, pick, setup, shot, teardown, temp, until } from './shell-lib.mjs';

const exe = process.platform === 'win32' ? '.exe' : '';
const jdk = (version) => {
  const home = temp(`java/jdk-${version}`);
  fs.mkdirSync(path.join(home, 'bin'));
  for (const n of ['java', 'javac']) fs.writeFileSync(path.join(home, 'bin', n + exe), '');
  fs.writeFileSync(path.join(home, 'release'), `IMPLEMENTOR="Test"\nJAVA_VERSION="${version}"\n`);
  return home;
};

before(async () => {
  await setup();
  // 表里已有扫描时间，就不会去扫描本机。
  fs.writeFileSync(path.join(env().dir, 'data', 'sdks.json'), JSON.stringify({ scanned: 1 }));
});
after(teardown);

test('添加 JDK，项目按版本文件选用；缺少时说明，可改为指定的版本', async () => {
  const [a, b] = [jdk('17.0.2'), jdk('1.8.0_191')];
  const project = temp('sdk project');
  fs.writeFileSync(path.join(project, '.java-version'), '21\n');
  await env().rpc('app.patchSettings', { patch: { ui: { 'layout.visible': null } } });
  await open(async (page) => {
    const p = await env().rpc('project.open', { path: project });
    await page.evaluate(async (dir) => (await import('/src/app/projects.ts')).openProjectPath(dir, 'this'), project);
    await page.locator('.shell').waitFor();
    await page.evaluate(async () => void (await import('/src/services.ts')).services.openSettings('sdk'));
    const add = async (home) => {
      await page.getByRole('button', { name: 'Add SDK…' }).click();
      await pick(page, home);
      await dialog(page).getByText(home).waitFor();
    };
    await add(a);
    await add(b);
    const row = dialog(page).locator('.sdk-row').filter({ hasText: 'JDK' });
    await row.getByText('JDK 21 is not installed').waitFor();
    await shot(page, 'sdk-missing');
    await row.getByRole('combobox').or(row.locator('button')).first().click();
    await page.getByRole('option', { name: '1.8.0_191' }).click();
    await row.getByText('1.8.0_191 · set for this project').waitFor();
    assert.deepEqual((await env().rpc('sdk.project', { project: p.id })).choices, { java: '8' });
    // 移除只去掉记录，不碰文件。
    await dialog(page).getByRole('treeitem', { name: /17\.0\.2/ }).click();
    await page.getByRole('button', { name: 'Remove from List' }).click();
    await until(async () => (await env().rpc('sdk.list')).sdks.length === 1, 'removed');
    assert.ok(fs.existsSync(a));
    await button(page, 'Cancel').click();
  });
});
