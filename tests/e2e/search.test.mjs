// 全局搜索与替换、快速打开、跳到定义、前进后退。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, button, dialog, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const mod = process.platform === 'darwin' ? 'Meta' : 'Control';
const FILES = {
  'api/OrderService.java': 'package demo;\n\npublic interface OrderService {\n    Order find(String id);\n}\n',
  'api/OrderServiceImpl.java': 'package demo;\n\npublic class OrderServiceImpl implements OrderService {\n    public Order find(String id) {\n        return null;\n    }\n}\n',
  'api/OrderController.java': 'package demo;\n\npublic class OrderController {\n    private OrderService orderService;\n\n    public Order get(String id) {\n        return orderService.find(id);\n    }\n}\n',
  'web/order.ts': 'export const order = 1;\nexport const orders = [order];\n',
  'web/user.ts': 'export const user = 1;\n',
};
const withFiles = (name, fn) => {
  const dir = temp(name);
  for (const [p, t] of Object.entries(FILES)) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), t);
  }
  return open(async (page) => {
    await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
    await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
    const tab = () => page.locator('[data-editor-area] [role=tab][aria-selected=true]').innerText();
    const caret = () => page.locator('.statusbar').innerText();
    await fn({ page, dir, read: (p) => fs.readFileSync(path.join(dir, p), 'utf8'), tab, at: (name, pos) => until(async () => (await tab()).trim() === name && (await caret()).includes(pos), `at ${name} ${pos}`) });
  });
};

test('查找：边输边搜、过滤、大小写与整词、打开结果、预览', () =>
  withFiles('搜索 查找', async ({ page, at }) => {
    await page.keyboard.press(`${mod}+Shift+F`);
    const win = page.locator('.srch');
    await win.getByLabel('Find', { exact: true }).waitFor();
    await page.keyboard.type('order');
    await win.getByText('13 matches in 4 files').waitFor();
    // 停在左边时放不下两栏：预览在结果下面。
    const box = (s) => win.locator(s).first().boundingBox();
    await until(async () => (await box('.srch-preview')).y > (await box('[role=tree]')).y + 100, 'preview below the results');
    await win.locator('.srch-preview').getByText('api/OrderController.java').waitFor();
    await shot(page, 'search');
    await win.getByLabel('File mask').fill('*.ts');
    await win.getByText('3 matches in 1 files').waitFor();
    await page.keyboard.press('Control+a');
    await win.getByRole('button', { name: /^Words/ }).click();
    await win.getByText('2 matches in 1 files').waitFor();
    await win.getByLabel('Find', { exact: true }).focus();
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await at('order.ts', '2:');
    await page.keyboard.press(`${mod}+Shift+F`);
    await win.getByRole('button', { name: /^Regex/ }).click();
    await win.getByLabel('Find', { exact: true }).fill('(');
    await page.getByText(/unclosed group/).first().waitFor();
    await win.getByLabel('Find', { exact: true }).fill('zzz9');
    await win.getByText('Nothing found').waitFor();
  }));

test('替换：预览新内容，移走一处，全部替换；未保存的编辑先保存', () =>
  withFiles('搜索 替换', async ({ page, read }) => {
    await page.evaluate(async () => (await import('/src/features/search/store.ts')).openSearch({ text: 'order', replace: true }));
    const win = page.locator('.srch');
    await win.getByLabel('File mask').fill('*.ts');
    await win.getByLabel('Replace with').fill('bill');
    await win.locator('.srch-new', { hasText: 'bill' }).first().waitFor();
    await win.getByText('3 matches in 1 files').waitFor();
    await win.getByRole('treeitem').filter({ hasText: 'orders' }).last().hover();
    await win.getByRole('treeitem').filter({ hasText: 'orders' }).last().getByRole('button', { name: 'Remove From Results' }).click();
    await win.getByText('2 matches in 1 files').waitFor();
    await shot(page, 'search-replace');
    await win.getByRole('button', { name: 'Replace All' }).click();
    await dialog(page).getByText('Replace 2 occurrences in 1 files with “bill”?').waitFor();
    await button(page, 'Replace').click();
    await until(() => read('web/order.ts') === 'export const bill = 1;\nexport const bills = [order];\n' || read('web/order.ts') === 'export const bill = 1;\nexport const orders = [bill];\n', 'replaced');
  }));

test('快速打开：文件、行号、定义、操作、最近的文件', () =>
  withFiles('搜索 打开', async ({ page, at }) => {
    const box = page.locator('.qopen');
    const type = async (text) => {
      await box.locator('input').fill(text);
      await until(() => page.evaluate(() => document.querySelector('.qopen .plist-active')?.textContent), 'result');
      await page.waitForTimeout(250);
    };
    await action(page, 'go.file');
    await type('oserim:4');
    await page.keyboard.press('Enter');
    await at('OrderServiceImpl.java', '4:');
    await action(page, 'go.symbol');
    await type('OrderService.find');
    await box.getByRole('option', { name: /find/ }).first().waitFor();
    await page.keyboard.press('Enter');
    await at('OrderService.java', '4:11');
    await page.keyboard.press(`${mod}+e`);
    await box.getByRole('option').first().waitFor();
    // 当前文件排在最后，直接回车回到上一个。
    await page.keyboard.press('Enter');
    await at('OrderServiceImpl.java', '4:');
    await page.keyboard.press('Shift');
    await page.keyboard.press('Shift');
    await type('settings');
    await shot(page, 'quick-open');
    await box.getByRole('option', { name: /^Settings/ }).first().click();
    await page.getByRole('dialog').or(page.locator('.settings')).first().waitFor();
  }));

test('跳到定义：按住 Ctrl 单击、快捷键、定义处改为找用法；后退回到原处', () =>
  withFiles('搜索 定义', async ({ page, at }) => {
    const openAt = (p, line, column) => page.evaluate(async ([p, line, column]) => {
      const { jump } = await import('/src/features/search/nav.ts');
      const root = (await import('/src/state/project.ts')).useProject.getState().project.path;
      jump({ root, path: p }, line, column);
    }, [p, line, column]);
    await openAt('api/OrderController.java', 6, 30);
    await at('OrderController.java', '7:31');
    // 接口与实现里各有一个：限定词说明是接口。
    await page.keyboard.press(`${mod}+b`);
    await at('OrderService.java', '4:11');
    await page.keyboard.press(process.platform === 'darwin' ? 'Meta+Alt+ArrowLeft' : 'Control+Alt+ArrowLeft');
    await at('OrderController.java', '7:');
    const word = page.locator('[data-editor-active] .cm-line').nth(3).getByText('OrderService', { exact: true });
    const target = (await word.count()) ? word : page.locator('[data-editor-active] .cm-line').nth(3);
    const b = await target.first().boundingBox();
    await page.keyboard.down(mod);
    await page.mouse.move(b.x + ((await word.count()) ? 20 : 120), b.y + 8);
    await page.locator('.def-link').waitFor();
    await page.mouse.down();
    await page.mouse.up();
    await page.keyboard.up(mod);
    await at('OrderService.java', '3:18');
    await action(page, 'go.usages');
    await page.locator('.srch').getByText(/matches in 3 files/).waitFor();
  }));

test('与任意文件比较：从项目里挑，也可以选项目外的', () =>
  withFiles('搜索 比较', async ({ page, dir }) => {
    await page.evaluate(async () => {
      const { jump } = await import('/src/features/search/nav.ts');
      jump({ root: (await import('/src/state/project.ts')).useProject.getState().project.path, path: 'web/order.ts' });
    });
    const tab = page.locator('[data-editor-active]');
    await tab.locator('.cm-content').waitFor();
    await action(page, 'file.compareWith');
    const box = page.locator('.qopen');
    await box.locator('input').fill('user.ts');
    await box.getByRole('option', { name: /user\.ts/ }).first().waitFor();
    await page.keyboard.press('Enter');
    await tab.getByText('export const user = 1;').first().waitFor();
    await tab.getByText('export const orders = [order];').first().waitFor();

    fs.writeFileSync(path.join(path.dirname(dir), 'outside.txt'), 'from outside\n');
    await page.evaluate(async (root) => (await import('/src/features/search/nav.ts')).jump({ root, path: 'web/order.ts' }), await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path));
    await action(page, 'file.compareWith');
    await box.getByRole('button', { name: 'Browse…' }).click();
    await dialog(page).locator('input').fill(path.join(path.dirname(dir), 'outside.txt'));
    await page.keyboard.press('Enter');
    await tab.getByText('from outside').first().waitFor();
  }));
