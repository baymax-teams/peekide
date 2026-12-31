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

test('勾选的 Profile 交给后端，换个地方也看得到；旧版本里的选择带过来（issue 6）', () => {
  const dir = temp('maven profile');
  write(dir, { 'a.txt': 'x' });
  return open(async (page) => {
    await openDir(page, dir);
    await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
    const id = await page.evaluate(async () => {
      const { id, path } = (await import('/src/state/project.ts')).useProject.getState().project;
      (await import('/src/state/settings.ts')).setUiState(`maven.options:${path}`, { profiles: ['dev'], skipTests: true });
      return id;
    });
    write(dir, { 'pom.xml': POM('<groupId>demo</groupId><artifactId>shop</artifactId><version>1.0</version><profiles><profile><id>dev</id></profile><profile><id>staging</id></profile></profiles>') });
    await page.locator('.stripe').getByRole('button', { name: 'Maven' }).waitFor({ timeout: 15000 });
    await action(page, 'toolWindow.maven');
    const row = (t) => page.locator('[data-tool-window=maven]').getByRole('treeitem').filter({ has: page.getByText(t, { exact: true }) });
    const chosen = () => env().rpc('maven.options', { project: id });
    assert.deepEqual(await chosen(), { profiles: ['dev'], skipTests: true, offline: false, alsoMake: true });
    assert.deepEqual(await page.evaluate(async () => Object.entries((await import('/src/state/settings.ts')).getSettings().ui).filter(([k, v]) => k.startsWith('maven.options:') && v !== undefined)), []);
    await row('Profiles').dblclick();
    // 连着点，最后一次的算数；外面改了文件、重新读取时不能退回去。
    await row('dev').dblclick();
    await row('staging').dblclick();
    await until(async () => (await chosen()).profiles.join() === 'staging', 'saved');
    write(dir, { 'pom.xml': fs.readFileSync(path.join(dir, 'pom.xml'), 'utf8').replace('<id>dev</id>', '<id>dev</id></profile><profile><id>prod</id>') });
    await row('prod').waitFor({ timeout: 15000 });
    assert.equal((await chosen()).profiles.join(), 'staging');
    assert.deepEqual([await row('staging').getAttribute('aria-checked'), await row('dev').getAttribute('aria-checked')], ['true', 'false']);
    await shot(page, 'maven-profiles');
  });
});

test('测试结果：失败的在前、看原因、跳到源码、只重跑失败的', async (t) => {
  const { sdks } = await env().rpc('sdk.list');
  if (!sdks.some((s) => s.kind === 'maven') || !sdks.some((s) => s.kind === 'java')) return t.skip('没有 Maven');
  const dir = temp('maven 测试');
  write(dir, {
    'pom.xml': POM('<groupId>demo</groupId><artifactId>t</artifactId><version>1.0</version><properties><maven.compiler.source>8</maven.compiler.source><maven.compiler.target>8</maven.compiler.target><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties><dependencies><dependency><groupId>junit</groupId><artifactId>junit</artifactId><version>4.12</version><scope>test</scope></dependency></dependencies>'),
    'src/test/java/demo/ATest.java': 'package demo;\n\nimport org.junit.*;\n\npublic class ATest {\n    @Test public void adds() {}\n\n    @Test public void bad() {\n        Assert.assertEquals(2, 1 + 2);\n    }\n    @Test @Ignore public void later() {}\n}\n',
  });
  await open(async (page) => {
    await openDir(page, dir);
    await page.locator('.stripe').getByRole('button', { name: 'Maven' }).waitFor({ timeout: 15000 });
    await page.evaluate(async () => (await import('/src/features/run/store.ts')).start({ config: { name: 'tests', type: 'maven', goals: ['test'] } }));
    const pane = page.locator('.run-pane:not([hidden])');
    await pane.locator('.tests-bar').getByText('1 of 3 failed').waitFor({ timeout: 90000 });
    await pane.getByText('1 skipped').waitFor();
    // 报告出来之后 Maven 还要收尾。输出只画看得见的几行，不能靠等某一行出现来判断。
    await until(() => page.evaluate(async () => (await import('/src/features/run/store.ts')).useRuns.getState().sessions.every((s) => s.phase === 'exited')), 'maven exited', 60000);
    const row = (n) => pane.locator('.tests').getByRole('treeitem').filter({ has: page.getByText(n, { exact: true }) });
    await row('bad').click();
    await pane.locator('.run-detail').getByText(/expected:<2> but was:<3>/).first().waitFor();
    await shot(page, 'tests');
    await pane.locator('.run-detail .rc-link', { hasText: 'ATest.java:9' }).click();
    await page.locator('.statusbar').getByText('9:1').waitFor();
    await row('bad').dblclick();
    await page.locator('.statusbar').getByText('8:23').waitFor();
    // 改好再只跑失败的那个。
    const f = path.join(dir, 'src/test/java/demo/ATest.java');
    fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace('1 + 2', '1 + 1'));
    await pane.getByRole('button', { name: 'Rerun Failed' }).click();
    await pane.getByText('All 1 passed').waitFor({ timeout: 90000 });
  });
});
