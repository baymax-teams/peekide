// 从文件管理器、其他工具打开文件：单文件窗口、写明所属工程、换成打开工程、按设置处理。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { dialog, env, open, settings, setup, shot, teardown, temp, until } from './shell-lib.mjs';
import { isolatedGitEnv } from './fixture.mjs';

before(setup);
after(teardown);

const make = (name, files, repo = false) => {
  const dir = temp(name);
  for (const [p, t] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), t);
  }
  if (repo) for (const a of [['init', '-q', '-b', 'main'], ['add', '.'], ['-c', 'user.name=t', '-c', 'user.email=t@example.com', 'commit', '-qm', 'first']]) execFileSync('git', a, { cwd: dir, env: isolatedGitEnv(env().demo) });
  return dir;
};
/** 浏览器里用 ?files= 模拟外壳交来的文件。 */
const outside = async (page, files) => {
  const u = new URL(page.url());
  u.searchParams.delete('welcome');
  u.searchParams.delete('project');
  for (const f of files) u.searchParams.append('files', f);
  await page.goto(u.href);
};
const tabs = (page) => page.locator('[data-editor-area] [role=tab]').allInnerTexts().then((l) => l.map((t) => t.trim()));
const active = (page) => page.locator('[data-editor-area] [role=tab][aria-selected=true]').innerText().then((t) => t.trim());
const JAVA = `package demo;\n\nclass Order {\n${Array.from({ length: 60 }, (_, i) => `    int v${i} = ${i};`).join('\n')}\n}\n`;

test('单文件窗口：定位、多个标签、编辑保存、没有项目功能', () => {
  const dir = make('外部 散件', { '笔记 a.txt': 'one\ntwo\n', 'Order.java': JAVA });
  return open(async (page) => {
    await outside(page, [path.join(dir, '笔记 a.txt'), `${path.join(dir, 'Order.java')}:40:9`]);
    await page.locator('.shell-files').waitFor();
    await until(async () => (await tabs(page)).length === 2, 'both files');
    assert.deepEqual(await tabs(page), ['笔记 a.txt', 'Order.java']);
    assert.equal(await active(page), 'Order.java');
    await page.locator('.statusbar').getByText('40:9').waitFor();
    assert.equal(await page.locator('.stripe, [data-tool-window], .run-gutter, [data-run-widget]').count(), 0);
    assert.equal(await page.locator('.files-owner').count(), 0, '不属于任何工程');
    await shot(page, 'outside-file');
    await page.locator('[data-editor-area] [role=tab]').first().click();
    await page.locator('[data-editor-active] .cm-content').click();
    await page.keyboard.press('Control+Home');
    await page.keyboard.type('zero\n');
    await page.keyboard.press('Control+s');
    await until(() => fs.readFileSync(path.join(dir, '笔记 a.txt'), 'utf8') === 'zero\none\ntwo\n', 'saved');
    await page.locator('[data-editor-active] .cm-content').click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Open in External Editor' }).waitFor();
    assert.equal(await page.getByRole('menuitem', { name: 'Git' }).count(), 0);
    await page.keyboard.press('Escape');
    // 没有动过最近项目，也没有在后端打开项目。
    assert.ok(!(await env().rpc('app.recent')).some((r) => r.path === dir));
  });
});

test('写明所属工程；换成打开工程时标签与光标带过去', () => {
  const dir = make('外部 工程', { 'pom.xml': '<project/>', 'src/Order.java': JAVA, 'README.md': '# hi\n' }, true);
  return open(async (page) => {
    await outside(page, [path.join(dir, 'README.md'), `${path.join(dir, 'src/Order.java')}:30`]);
    const owner = page.locator('.files-owner');
    await owner.getByText('Open project “外部 工程”').waitFor();
    await page.locator('.statusbar').getByText('30:1').waitFor();
    await shot(page, 'outside-owner');
    await owner.click();
    await page.locator('.stripe').first().waitFor({ timeout: 20000 });
    await until(async () => (await tabs(page)).length === 2, 'tabs came along');
    assert.equal(await active(page), 'Order.java');
    await page.locator('.statusbar').getByText('30:1').waitFor();
    // 现在是项目里的文件了：有 Git 状态，路径相对项目。
    await until(async () => (await page.evaluate(async () => (await import('/src/state/layout.ts')).useLayout.getState().editors.map((e) => e.props.file.path))).join() === 'README.md,src/Order.java', 'project paths');
  });
});

test('设置为打开所在工程，或每次询问并记住', () => {
  const dir = make('外部 设置', { 'package.json': '{}', 'a.js': 'let a = 1;\n' }, true);
  return open(async (page) => {
    await env().rpc('app.patchSettings', { patch: { appearance: { openFilesIn: 'project' } } });
    await outside(page, [path.join(dir, 'a.js')]);
    await page.locator('.stripe').first().waitFor({ timeout: 20000 });
    await until(async () => (await tabs(page)).join() === 'a.js', 'opened in the project');
    await env().rpc('app.patchSettings', { patch: { appearance: { openFilesIn: 'ask' } } });
    await outside(page, [path.join(dir, 'a.js')]);
    await dialog(page).getByText('It belongs to the project “外部 设置”.').waitFor();
    await shot(page, 'outside-ask');
    await dialog(page).getByText('Remember my choice').click();
    await dialog(page).getByRole('button', { name: 'Only the File' }).click();
    await page.locator('.shell-files').waitFor();
    await until(async () => (await tabs(page)).join() === 'a.js', 'only the file');
    assert.equal((await settings(page)).appearance.openFilesIn, 'file');
    await env().rpc('app.patchSettings', { patch: { appearance: { openFilesIn: 'file' } } });
  });
});

test('从别处点过来看改动：没提交的、AI 这一轮的、只看一个文件', () => {
  const dir = make('外部 改动', { 'a.js': 'let a = 1;\n', 'lib/b.js': 'let b = 1;\n' }, true);
  return open(async (page) => {
    const show = (req) => page.evaluate(async (r) => (await import('/src/services.ts')).services.showChanges(r), req);
    const files = () => page.evaluate(async () => { const s = (await import('/src/state/layout.ts')).useLayout.getState(); const e = s.editors.find((x) => x.id === s.activeEditor); return (e?.props.req ?? e?.props.request)?.files.map((f) => f.path).join() ?? ''; });
    await show({});
    await page.getByText('There are no uncommitted changes here.').first().waitFor();
    fs.writeFileSync(path.join(dir, 'a.js'), 'let a = 2;\n');
    fs.writeFileSync(path.join(dir, 'new.js'), 'let n = 1;\n');
    await show({});
    await until(async () => (await files()) === 'a.js,new.js', 'uncommitted changes');
    // 这一轮只算开始之后的。
    const id = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.id);
    await env().rpc('review.start', { project: id, title: 'round' });
    fs.writeFileSync(path.join(dir, 'lib/b.js'), 'let b = 2;\n');
    await show({ round: true });
    await until(async () => (await files()) === 'lib/b.js', 'changes of the round');
    assert.equal(await page.evaluate(async () => (await import('/src/state/layout.ts')).useLayout.getState().visible.review), true);
    await shot(page, 'outside-review');
    await show({ within: { root: await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.roots[0]), path: 'lib' } });
    await until(async () => (await files()) === 'lib/b.js', 'only below a directory');
  }, { project: dir });
});

test('从外部打开的文件属于留在后台的项目：换到那个项目再打开', () => {
  const [a, b] = [make('外部 甲', { 'src/a.js': 'one\ntwo\nthree\n' }), make('外部 乙', { 'b.js': 'b\n' })];
  return open(async (page) => {
    await env().rpc('app.patchSettings', { patch: { ui: { 'doNotAsk.openProject': 'tabs' } } });
    const go = (d) => page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), d);
    const project = () => page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project?.name);
    const arrive = (l) => page.evaluate(async (l) => (await import('/src/app/loose.ts')).openOutside(l), l);
    await go(a);
    await go(b);
    await until(async () => (await project()) === path.basename(b), 'second project');
    await arrive([path.join(a, 'src', 'a.js')]);
    await until(async () => (await project()) === path.basename(a), 'switched to its project');
    await until(async () => (await active(page)) === 'a.js', 'and opened there');
    await arrive([path.join(b, 'b.js'), path.join(a, 'src', 'a.js')]);
    await until(async () => (await project()) === path.basename(a) && (await active(page)) === 'a.js', 'one after the other, ending on the last');
    await go(b);
    assert.deepEqual(await tabs(page), ['b.js']);
  });
});
