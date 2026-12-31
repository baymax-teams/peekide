// 文件树：新建、改名、拖动、剪贴、删除；打开着的文件跟着走。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { isolatedGitEnv } from './fixture.mjs';
import { action, button, dialog, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const mod = process.platform === 'darwin' ? 'Meta' : 'Control';
const git = (cwd, ...a) => execFileSync('git', a, { cwd, env: isolatedGitEnv(env().demo) }).toString();

async function withTree(name, files, fn) {
  const dir = temp(name);
  git(dir, 'init', '-q');
  for (const [p, t] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), t);
  }
  git(dir, 'add', '-A');
  git(dir, 'commit', '-qm', 'init');
  await open(
    async (page) => {
      await action(page, 'toolWindow.files');
      const tree = page.locator('[data-files-tree]');
      const row = (n) => tree.getByRole('treeitem').filter({ has: page.getByText(n, { exact: true }) }).first();
      const menu = async (n, ...items) => {
        await row(n).click({ button: 'right' });
        for (const i of items) await page.locator('[role=menuitem]').filter({ has: page.getByText(i, { exact: true }) }).last().click();
      };
      const fill = async (v) => {
        await dialog(page).locator('input').fill(v);
        await page.keyboard.press('Enter');
      };
      const tabs = () => page.locator('[data-editor-area] [role=tab]').allInnerTexts();
      await row('src').waitFor();
      await fn({ page, dir, row, menu, fill, tabs, has: (p) => fs.existsSync(path.join(dir, p)) });
    },
    { project: dir },
  );
}

test('新建文件、目录与 Java 类；名称不合法时说明原因', () =>
  withTree('树 新建', { 'src/main/java/shop/A.java': 'package shop;\n', 'src/x.txt': 'x' }, async ({ page, dir, row, menu, fill, tabs, has }) => {
    await menu('src', 'New', 'File');
    await dialog(page).locator('input').fill('a/../b');
    await page.getByText('cannot be used as a name').first().waitFor();
    await fill('docs/说明.md');
    await row('说明.md').waitFor();
    await until(async () => (await tabs()).some((t) => t.includes('说明.md')), 'opened');
    assert.ok(has('src/docs/说明.md'));

    await menu('docs', 'New', 'Directory');
    await fill('空目录');
    await row('空目录').waitFor();

    // 根节点旁边也显示分支名 main，因此直接展开到文件。
    await page.evaluate(async (root) => (await import('/src/features/history/FilesView.tsx')).selectOpenedFile({ root, path: 'src/main/java/shop/A.java' }), dir);
    await menu('shop', 'New', 'Java Class');
    await fill('dao.UserMapper');
    await until(() => has('src/main/java/shop/dao/UserMapper.java'), 'class');
    assert.equal(fs.readFileSync(path.join(dir, 'src/main/java/shop/dao/UserMapper.java'), 'utf8'), 'package shop.dao;\n\npublic class UserMapper {\n}\n');
    await shot(page, 'files-new');
  }));

test('只有一层的目录并成一行：包名用点，新建进最里面；分开后仍展开着；可以关掉', () =>
  withTree('树 合并', { 'src/main/java/com/shop/web/A.java': 'package com.shop.web;\n', 'src/main/java/com/shop/web/api/B.java': 'package com.shop.web.api;\n', 'src/x.txt': 'x', 'docs/zh/guide/a.md': 'a\n' }, async ({ page, dir, row, menu, fill, has }) => {
    const names = () => page.locator('[data-files-tree] [role=treeitem]').allInnerTexts().then((l) => l.map((t) => t.trim().split(/\s{2,}|\n/)[0]).slice(1));
    await row('docs/zh/guide').waitFor();
    await row('src').dblclick();
    await row('main/java').dblclick();
    await row('com.shop.web').dblclick();
    await row('A.java').waitFor();
    assert.deepEqual(await names(), ['docs/zh/guide', 'src', 'main/java', 'com.shop.web', 'api', 'A.java', 'x.txt']);
    await shot(page, 'files-compact');

    await menu('com.shop.web', 'New', 'Java Class');
    await fill('C');
    await until(() => has('src/main/java/com/shop/web/C.java'), 'created in the innermost folder');
    await row('C.java').waitFor();

    // 中间一层多了别的内容，就分成几行；看着的内容还在。
    fs.writeFileSync(path.join(dir, 'src/main/java/com/shop/Main.java'), 'package com.shop;\n');
    await row('Main.java').waitFor({ timeout: 15000 });
    await until(async () => JSON.stringify(await names()) === JSON.stringify(['docs/zh/guide', 'src', 'main/java', 'com.shop', 'web', 'api', 'A.java', 'C.java', 'Main.java', 'x.txt']), 'split and still open');
    fs.rmSync(path.join(dir, 'src/main/java/com/shop/Main.java'));
    await row('com.shop.web').waitFor({ timeout: 15000 });
    await row('C.java').waitFor();

    await page.locator('[data-tool-window=files]').getByRole('button', { name: 'View Options' }).click();
    await page.getByRole('menuitemcheckbox', { name: 'Compact Middle Folders' }).click();
    await row('com').waitFor();
    // 各目录分别读回来，刚删的文件所在的那一层可能晚一点。
    await until(async () => JSON.stringify(await names()) === JSON.stringify(['docs', 'src', 'main', 'java', 'com', 'shop', 'web', 'api', 'A.java', 'C.java', 'x.txt']), 'one row for each folder');
  }));

test('改名：打开着的文件保存后换到新名字，Git 视为改名', () =>
  withTree('树 改名', { 'src/order.txt': '1\n2\n3\n', 'src/z.txt': 'z\n' }, async ({ page, dir, row, fill, tabs, has }) => {
    await row('src').dblclick();
    await row('order.txt').dblclick();
    await page.locator('[data-editor-active] .cm-content').click();
    await page.keyboard.press(`${mod}+End`);
    await page.keyboard.type('4');
    await row('order.txt').click();
    await page.keyboard.press('F2');
    await dialog(page).locator('input').waitFor();
    assert.deepEqual(await dialog(page).locator('input').evaluate((e) => [e.selectionStart, e.selectionEnd]), [0, 5]);
    await fill('z.txt');
    await page.getByText('“src/z.txt” already exists').first().waitFor();
    assert.ok(has('src/order.txt'));
    await row('order.txt').click();
    await page.keyboard.press('F2');
    await fill('bill.txt');
    await until(async () => (await tabs()).join().includes('bill.txt') && !(await tabs()).join().includes('order.txt'), 'tab follows');
    assert.equal(fs.readFileSync(path.join(dir, 'src/bill.txt'), 'utf8'), '1\n2\n3\n4');
    assert.match(git(dir, 'status', '--porcelain'), /^RM? +src\/order\.txt -> src\/bill\.txt/);
  }));

test('改键之后项目树跟着变，菜单上写的也是新的键', () =>
  withTree('树 改键', { 'src/x.txt': 'x\n', 'a.txt': 'a\n', 'b.txt': 'b\n' }, async ({ page, row, fill, has }) => {
    const name = await page.evaluate(async () => ((await import('/src/platform.ts')).isMac ? 'keymap.mac' : 'keymap.win'));
    const keymap = (v) => page.evaluate(async ([n, v]) => (await import('/src/state/settings.ts')).setUiState(n, v), [name, v]);
    await keymap(JSON.stringify({ custom: true, map: { 'list.edit': ['F8'], 'list.delete': [] } }));
    await row('a.txt').click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Rename…' }).getByText('F8').waitFor();
    assert.equal(await page.getByRole('menuitem', { name: 'Delete…' }).locator('.menu-shortcut').count(), 0);
    await page.keyboard.press('Escape');
    await row('a.txt').click();
    await page.keyboard.press('F2');
    await page.keyboard.press('Delete');
    await page.waitForTimeout(300);
    assert.equal(await dialog(page).count(), 0, '原来的键不再有用');
    await page.keyboard.press('F8');
    await fill('c.txt');
    await until(() => has('c.txt') && !has('a.txt'), 'renamed');
    // 改名后要重新排序，等列表排好再点，免得点到挪过来的那一行。
    await row('c.txt').waitFor();
    await row('a.txt').waitFor({ state: 'detached' });
    await keymap(undefined);
    await row('b.txt').click();
    await page.keyboard.press('Delete');
    await dialog(page).getByText('b.txt').first().waitFor();
    await page.keyboard.press('Escape');
  }));

test('改名的结果还没回来，用户就点了别的文件：选中不会被抢回去', () =>
  withTree('树 抢选中', { 'src/x.txt': 'x\n', 'a.txt': 'a\n', 'b.txt': 'b\n' }, async ({ page, row, fill }) => {
    // 磁盘通知先到，文件树已经是新的；结果晚一步。
    let late;
    await page.route('**/rpc', async (route) => {
      if (route.request().postDataJSON()?.cmd !== 'files.move') return route.continue();
      const response = await route.fetch();
      await new Promise((r) => (late = r));
      await route.fulfill({ response });
    });
    const rename = async (from, to) => {
      await row(from).click();
      await page.keyboard.press('F2');
      await fill(to);
      await row(to).waitFor();
      await row('b.txt').click();
      late();
      await page.waitForTimeout(700);
      await page.keyboard.press('Delete');
      await dialog(page).getByText('b.txt').first().waitFor();
      await page.keyboard.press('Escape');
      await dialog(page).waitFor({ state: 'detached' });
    };
    await rename('a.txt', 'c.txt');
    // 开着标签的文件改名后会重新打开，也不抢。
    await row('c.txt').dblclick();
    await page.locator('[data-editor-area] .cm-content').waitFor();
    await rename('c.txt', 'd.txt');
  }));

test('复制粘贴、剪切粘贴、拖动、删除到回收站', () =>
  withTree('树 移动', { 'src/a.txt': 'a\n', 'lib/b.txt': 'b\n', 'c.txt': 'c\n' }, async ({ page, row, menu, has }) => {
    await row('c.txt').click();
    await page.keyboard.press(`${mod}+c`);
    await page.keyboard.press(`${mod}+v`);
    await row('c (2).txt').waitFor();
    await row('c (2).txt').click();
    await page.keyboard.press(`${mod}+x`);
    await menu('lib', 'Paste');
    await until(() => has('lib/c (2).txt') && !has('c (2).txt'), 'cut and paste');

    // 粘贴后树还在展开与刷新，等各行停在原处再拖。
    const boxes = async () => JSON.stringify([await row('c.txt').boundingBox(), await row('src').boundingBox()]);
    let last = '';
    await until(async () => {
      const now = await boxes();
      const still = now === last && !now.includes('null');
      last = now;
      if (!still) await page.waitForTimeout(400);
      return still;
    }, 'rows settle');
    const [from, to] = JSON.parse(last);
    await page.mouse.move(from.x + 60, from.y + 8);
    await page.mouse.down();
    await page.mouse.move(to.x + 70, to.y + 10, { steps: 6 });
    await page.mouse.up();
    await dialog(page).getByText('Move “c.txt” to “src”?').waitFor();
    await shot(page, 'files-move');
    // 移动之后要重读目录；读得慢时用户已经选了别的，选中不能被抢走。
    const slow = async (route) => {
      if (route.request().postDataJSON()?.cmd === 'files.list') await new Promise((r) => setTimeout(r, 700));
      await route.continue().catch(() => {});
    };
    await page.route('**/rpc', slow);
    await button(page, 'Move').click();
    await until(() => has('src/c.txt') && !has('c.txt'), 'dragged');

    await row('lib').click();
    await page.waitForTimeout(1600);
    await page.unroute('**/rpc', slow);
    await page.keyboard.press('Delete');
    await dialog(page).getByText('Move the directory “lib”').waitFor();
    await button(page, 'Delete').click();
    await until(() => !has('lib'), 'deleted');
    await row('lib').waitFor({ state: 'detached' });
    assert.ok(fs.readdirSync(path.join(env().dir, 'trash')).some((n) => n.endsWith('-lib')));
  }));
