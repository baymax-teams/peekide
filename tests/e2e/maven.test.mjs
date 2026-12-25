// Maven 面板：模块树、选项、执行目标、依赖。需要本机有 Maven，没有时跳过执行部分。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, dialog, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const POM = (body) => `<project xmlns="http://maven.apache.org/POM/4.0.0"><modelVersion>4.0.0</modelVersion>${body}</project>`;
const FILES = {
  'pom.xml': POM('<groupId>demo</groupId><artifactId>shop</artifactId><version>1.0</version><packaging>pom</packaging><modules><module>core</module><module>app</module></modules><properties><maven.compiler.source>8</maven.compiler.source><maven.compiler.target>8</maven.compiler.target></properties><profiles><profile><id>dev</id></profile></profiles>'),
  'core/pom.xml': POM('<parent><groupId>demo</groupId><artifactId>shop</artifactId><version>1.0</version></parent><artifactId>core</artifactId>'),
  'app/pom.xml': POM('<parent><groupId>demo</groupId><artifactId>shop</artifactId><version>1.0</version></parent><artifactId>app</artifactId><dependencies><dependency><groupId>demo</groupId><artifactId>core</artifactId><version>1.0</version></dependency></dependencies><build><plugins><plugin><groupId>org.springframework.boot</groupId><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build>'),
};
const write = (dir, files) => {
  for (const [p, t] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), t);
  }
};
const openDir = (page, dir) => page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);

test('没有 pom.xml 时窗口不出现；加上之后出现', () => {
  const dir = temp('maven 无');
  write(dir, { 'a.txt': 'x' });
  return open(async (page) => {
    await openDir(page, dir);
    await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
    const button = page.locator('.stripe').getByRole('button', { name: 'Maven' });
    assert.equal(await button.count(), 0);
    write(dir, { 'pom.xml': FILES['pom.xml'] });
    await button.waitFor({ timeout: 15000 });
  });
});

test('模块、选项与执行；依赖窗口', () => {
  const dir = temp('maven 工程');
  write(dir, FILES);
  return open(async (page) => {
    await openDir(page, dir);
    await page.locator('.stripe').getByRole('button', { name: 'Maven' }).waitFor({ timeout: 15000 });
    await action(page, 'toolWindow.maven');
    const win = page.locator('[data-tool-window=maven]');
    const row = (t) => win.getByRole('treeitem').filter({ has: page.getByText(t, { exact: true }) });
    await row('validate').first().waitFor();
    await win.getByText('Skip tests').click();
    await row('Profiles').dblclick();
    await row('dev').dblclick();
    await shot(page, 'maven');
    const shells = await env().rpc('sdk.list');
    if (!shells.sdks.some((s) => s.kind === 'maven') || !shells.sdks.some((s) => s.kind === 'java')) return;
    await row('validate').first().dblclick();
    const text = async () => (await page.locator('.run-pane:not([hidden]) .cm-content').innerText()).replace(/\u200b/g, '');
    await until(async () => (await text().catch(() => '')).includes('BUILD SUCCESS'), 'built', 60000);
    assert.match(await text(), /-DskipTests -P dev validate/);

    await row('app').dblclick();
    await row('app').click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Show Dependencies…' }).click();
    await dialog(page).getByRole('treeitem').filter({ hasText: 'core' }).waitFor({ timeout: 60000 });
    await shot(page, 'maven-deps');
  });
});
