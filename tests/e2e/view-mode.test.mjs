// 工具窗口的视图模式：停靠固定、停靠不固定、浮在内容上、浮动、独立窗口。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, open, ready, settings, setup, shop, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const mod = process.platform === 'darwin' ? 'Meta' : 'Control';
const FILES = { 'a.txt': 'apple\nbanana\napple pie\n', 'b.txt': 'cherry\napple\n', 'long.txt': Array.from({ length: 80 }, (_, i) => `line ${i + 1}`).join('\n') };
const withFiles = (name, fn) => {
  const dir = temp(name);
  for (const [p, t] of Object.entries(FILES)) fs.writeFileSync(path.join(dir, p), t);
  return open(async (page, ctx) => {
    await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
    await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
    await page.locator('[data-files-tree]').getByRole('treeitem', { name: 'long.txt' }).dblclick();
    await page.locator('[data-editor-area] .cm-content').waitFor();
    await fn({ page, ctx, dir });
  });
};
const tool = (page, id) => page.locator(`[data-tool-window=${id}]`);
const setMode = async (page, id, name) => {
  await tool(page, id).hover();
  await tool(page, id).locator('.tw-buttons').getByRole('button', { name: 'Options' }).click();
  await page.getByRole('menuitem', { name: 'View Mode' }).click();
  await page.getByRole('menuitemcheckbox', { name, exact: true }).or(page.getByRole('menuitem', { name, exact: true })).first().click();
};
const box = (l) => l.boundingBox();
const near = (a, b, d = 3) => assert.ok(Math.abs(a - b) <= d, `${a} ≈ ${b}`);

test('浮动、浮在内容上、停靠不固定：位置、收起时机、内容不重来', () =>
  withFiles('视图 模式', async ({ page }) => {
    const editor = page.locator('[data-editor-area]');
    // 查找和项目树停在同一个位置，先把那里空出来。
    await page.evaluate(async () => (await import('/src/state/layout.ts')).setToolWindowVisible('files', false));
    await tool(page, 'files').waitFor({ state: 'hidden' });
    const whole = await box(editor);
    await page.keyboard.press(`${mod}+Shift+F`);
    const find = tool(page, 'search');
    await find.getByLabel('Find', { exact: true }).fill('apple');
    await find.getByText('3 matches in 2 files').waitFor();
    assert.ok((await box(editor)).width < whole.width - 100, '停靠时编辑区让出地方');
    await find.evaluate((e) => (e.mark = 'same'));

    // 浮动：不占地方，点编辑区也不收起，可以拖动、缩放，位置会记住。
    await setMode(page, 'search', 'Float');
    assert.equal(await find.getAttribute('data-view-mode'), 'float');
    near((await box(editor)).height, whole.height);
    assert.equal(await find.evaluate((e) => e.mark), 'same', '还是同一个元素');
    assert.equal(await find.getByLabel('Find', { exact: true }).inputValue(), 'apple');
    await editor.locator('.cm-content').click({ position: { x: 5, y: 5 } });
    assert.ok(await find.isVisible());
    const from = await box(find);
    const title = await box(find.locator('.tw-title'));
    await page.mouse.move(title.x + title.width + 60, title.y + 10);
    await page.mouse.down();
    await page.mouse.move(title.x + title.width + 90, title.y + 50, { steps: 4 });
    await page.mouse.up();
    const to = await box(find);
    near(to.x - from.x, 30);
    near(to.y - from.y, 40);
    await page.mouse.move(to.x + to.width - 7, to.y + to.height - 7);
    await page.mouse.down();
    await page.mouse.move(to.x + to.width - 107, to.y + to.height - 67, { steps: 4 });
    await page.mouse.up();
    const small = await box(find);
    near(small.width, to.width - 100, 5);
    near(small.height, to.height - 60, 5);
    await shot(page, 'view-float');
    // 同一侧停靠的另一个窗口可以同时显示。
    await action(page, 'toolWindow.run');
    await tool(page, 'run').waitFor();
    assert.ok(await find.isVisible());
    await action(page, 'toolWindow.hideActive');
    // 主窗口变小后仍抓得到标题；最大化与还原。
    await page.setViewportSize({ width: 820, height: 520 });
    const squeezed = await box(find);
    assert.ok(squeezed.x + 100 < 820 && squeezed.y + 40 < 520, JSON.stringify(squeezed));
    await page.setViewportSize({ width: 1280, height: 800 });
    await find.locator('.tw-header').dblclick({ position: { x: 200, y: 10 } });
    assert.ok((await box(find)).width > 1000);
    await find.locator('.tw-header').dblclick({ position: { x: 200, y: 10 } });
    near((await box(find)).width, small.width, 5);

    // 浮在内容上：不挤占，点编辑区就收起，再打开还是这个模式。
    await setMode(page, 'search', 'Undock');
    near((await box(editor)).height, whole.height);
    const over = await box(find);
    near(over.y + over.height, whole.y + whole.height, 6);
    await shot(page, 'view-undock');
    // 它盖着编辑区的左半边，点右边露出来的地方。
    await page.mouse.click(whole.x + whole.width - 60, whole.y + whole.height / 2);
    await find.waitFor({ state: 'hidden' });
    await action(page, 'toolWindow.search');
    await find.waitFor();
    assert.equal(await find.getAttribute('data-view-mode'), 'undock');

    // 停靠不固定：占地方；打开菜单不算离开，点编辑区才收起。
    await setMode(page, 'search', 'Dock Unpinned');
    assert.ok((await box(editor)).width < whole.width - 100);
    await tool(page, 'search').locator('.tw-buttons').getByRole('button', { name: 'Options' }).click();
    await page.keyboard.press('Escape');
    assert.ok(await find.isVisible());
    await editor.locator('.cm-content').click({ position: { x: 5, y: 5 } });
    await find.waitFor({ state: 'hidden' });
    near((await box(editor)).width, whole.width);

    // 停靠固定：一直在。
    await action(page, 'toolWindow.search');
    await setMode(page, 'search', 'Dock Pinned');
    await editor.locator('.cm-content').click({ position: { x: 5, y: 5 } });
    assert.ok(await find.isVisible());
    assert.equal(await find.evaluate((e) => e.mark), 'same');
    assert.equal(await find.getByLabel('Find', { exact: true }).inputValue(), 'apple');
    assert.equal((await settings(page)).ui['layout.viewMode'].search, 'pinned');
  }));

test('独立窗口：条件与结果带过去，打开文件在主窗口，关掉或换模式时带回来', () =>
  withFiles('视图 窗口', async ({ page, ctx }) => {
    const popup = async (f) => {
      const [p] = await Promise.all([ctx.waitForEvent('page'), f()]);
      p.setDefaultTimeout(10000);
      return p;
    };
    await page.keyboard.press(`${mod}+Shift+F`);
    const here = tool(page, 'search');
    await here.getByLabel('Find', { exact: true }).fill('apple');
    await here.getByText('3 matches in 2 files').waitFor();
    let win = await popup(() => setMode(page, 'search', 'Window'));
    let find = tool(win, 'search');
    await find.getByText('3 matches in 2 files').waitFor();
    assert.equal(await find.getByLabel('Find', { exact: true }).inputValue(), 'apple');
    assert.equal(await win.locator('.stripe, .titlebar').count(), 0, '只有这一个工具窗口');
    await here.waitFor({ state: 'hidden' });
    await shot(win, 'view-window');

    // 打开结果：标签出现在主窗口。
    await find.getByLabel('Find', { exact: true }).focus();
    await win.keyboard.press('ArrowDown');
    await win.keyboard.press('ArrowDown');
    await win.keyboard.press('Enter');
    await page.locator('[data-editor-area] [role=tab][aria-selected=true]', { hasText: 'a.txt' }).waitFor();
    assert.equal(await win.locator('[data-editor-area] [role=tab]').count(), 0);

    // 在主窗口发起的新查找送到独立窗口；没有新的查找时不会盖掉那边改过的条件。
    await page.evaluate(async () => (await import('/src/features/search/store.ts')).openSearch({ text: 'cherry' }));
    await find.getByText('1 matches in 1 files').waitFor();
    await find.getByLabel('Find', { exact: true }).fill('banana');
    await find.getByText('1 matches in 1 files').waitFor();
    await action(page, 'toolWindow.search');
    await win.waitForTimeout(300);
    assert.equal(await find.getByLabel('Find', { exact: true }).inputValue(), 'banana');

    // 用户关掉：主窗口那边算收起；再打开时条件还在。
    await Promise.all([win.waitForEvent('close'), win.evaluate(async () => void (await import('/src/app/window.ts')).closeWindow())]);
    await until(async () => !(await page.evaluate(async () => (await import('/src/state/layout.ts')).useLayout.getState().visible.search)), 'hidden after closing');
    win = await popup(() => action(page, 'toolWindow.search'));
    find = tool(win, 'search');
    await until(async () => (await find.getByLabel('Find', { exact: true }).inputValue()) === 'banana', 'query is back');

    // 从独立窗口换回停靠。
    await Promise.all([win.waitForEvent('close'), setMode(win, 'search', 'Dock Pinned').catch(() => {})]);
    await here.waitFor();
    assert.equal(await here.getByLabel('Find', { exact: true }).inputValue(), 'banana');
  }));

test('终端移到独立窗口再移回来，里面的程序不中断', () =>
  withFiles('视图 终端', async ({ page, ctx }) => {
    await action(page, 'toolWindow.terminal');
    const screen = (p) => p.evaluate(async () => (await import('/src/features/terminal/store.ts')).useTerminals.getState().tabs.map((t) => { const b = t.pane.term.buffer.active; return Array.from({ length: b.length }, (_, i) => b.getLine(i)?.translateToString(true) ?? '').join('\n'); }));
    const type = async (p, text) => {
      await tool(p, 'terminal').locator('.xterm-helper-textarea').first().focus();
      await p.keyboard.type(text);
      await p.keyboard.press('Enter');
    };
    await tool(page, 'terminal').locator('.xterm-screen').waitFor({ timeout: 15000 });
    await until(async () => (await screen(page))[0]?.trim(), 'prompt', 20000);
    await type(page, 'echo one-$((1+1))x || echo');
    await until(async () => /one-/.test((await screen(page))[0]), 'first output', 15000);
    const [win] = await Promise.all([ctx.waitForEvent('page'), setMode(page, 'terminal', 'Window')]);
    win.setDefaultTimeout(10000);
    await until(async () => /one-/.test((await screen(win))[0] ?? ''), 'output moved along', 15000);
    assert.equal((await screen(win)).length, 1, '没有另开一个');
    assert.equal((await screen(page)).length, 0);
    await type(win, 'echo second');
    await until(async () => ((await screen(win))[0].match(/second/g) ?? []).length >= 2, 'still running', 15000);
    await Promise.all([win.waitForEvent('close'), setMode(win, 'terminal', 'Float').catch(() => {})]);
    await until(async () => /second/.test((await screen(page))[0] ?? ''), 'back in the main window', 15000);
    assert.equal(await tool(page, 'terminal').getAttribute('data-view-mode'), 'float');
  }));

test('终端在独立窗口里时换项目标签：内容收回来，换回来还在，程序不中断', () =>
  withFiles('视图 换项目', async ({ page, ctx, dir }) => {
    const other = temp('视图 另一个');
    const go = (d) => page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), d);
    const screen = (p) => p.evaluate(async () => {
      const { terminalsOf, useTerminals } = await import('/src/features/terminal/store.ts');
      return terminalsOf(useTerminals.getState()).tabs.map((t) => Array.from({ length: t.pane.term.buffer.active.length }, (_, i) => t.pane.term.buffer.active.getLine(i).translateToString(true)).join('\n'));
    });
    await page.evaluate(async () => (await import('/src/state/settings.ts')).patchSettings({ ui: { 'doNotAsk.openProject': 'tabs' } }));
    await action(page, 'toolWindow.terminal');
    await until(async () => (await screen(page))[0]?.trim(), 'prompt', 20000);
    const [win] = await Promise.all([ctx.waitForEvent('page'), setMode(page, 'terminal', 'Window')]);
    win.setDefaultTimeout(10000);
    await until(async () => (await screen(win))[0]?.trim(), 'moved to its own window', 15000);
    await tool(win, 'terminal').locator('.xterm-helper-textarea').first().focus();
    await win.keyboard.type('echo kept-$((40+2))x || echo');
    await win.keyboard.press('Enter');
    await until(async () => ((await screen(win))[0].match(/kept-/g) ?? []).length >= 2, 'typed there', 15000);

    await Promise.all([win.waitForEvent('close'), go(other)]);
    await page.getByRole('tab', { name: '视图 另一个', selected: true }).waitFor();
    assert.deepEqual(await screen(page), [], '不跟到另一个项目');
    await go(dir);
    // 标签收回来了；内容等显示出来才读。
    await until(async () => (await screen(page)).length === 1, 'still there after coming back');
    const [again] = await Promise.all([ctx.waitForEvent('page'), action(page, 'toolWindow.terminal')]);
    await until(async () => /kept-/.test((await screen(again))[0] ?? ''), 'and in its window again', 15000);
    assert.equal((await screen(again)).length, 1);
  }));

test('Git 日志放进独立窗口：差异在主窗口打开', () =>
  open(async (page, ctx) => {
    await until(() => ready(page), 'ready');
    const [win] = await Promise.all([ctx.waitForEvent('page'), setMode(page, 'git', 'Window')]);
    win.setDefaultTimeout(15000);
    const rows = win.locator('[data-context="log.table"] [role=row]');
    await rows.first().waitFor();
    await rows.nth(1).click();
    await win.locator('.log-changes, [data-context^="log.changes"]').getByRole('treeitem').first().waitFor();
    await shot(win, 'view-window-git');
    await win.locator('.log-changes, [data-context^="log.changes"]').getByRole('treeitem').last().dblclick();
    await page.locator('[data-editor-area] [role=tab][aria-selected=true]').waitFor();
    assert.equal(await win.locator('[data-editor-area] [role=tab]').count(), 0);
    await win.close();
  }, { project: shop() }));

test('放大：底部的只挤掉编辑区，两侧照常；没有打开文件时底部的占满', () =>
  open(async (page) => {
    const editor = page.locator('[data-editor-area]');
    const [git, run, files, commit] = ['git', 'run', 'files', 'commit'].map((id) => tool(page, id));
    const stripe = (name) => page.locator('.stripe').getByRole('button', { name, exact: true }).click();
    const grow = (w) => w.locator('.tw-buttons').getByRole('button', { name: 'Maximize', exact: true });
    const tall = async (w) => (await box(w)).height > 600;

    // 没有打开文件：运行窗口和 Git 一样占满，不留空的编辑区，也就没有“最大化”。
    await stripe('Run');
    await run.waitFor();
    assert.ok(!(await editor.isVisible()) && (await tall(run)));
    await run.hover();
    assert.equal(await grow(run).count(), 0);
    await shot(page, 'max-empty');

    // 打开文件后上下各半；放大运行窗口，左边的提交、项目照样能开。
    const go = (file) => page.evaluate(async (f) => { const { services } = await import('/src/services.ts'); const { useProject } = await import('/src/state/project.ts'); services.openFile({ ref: { kind: 'worktree', root: useProject.getState().project.path, path: f } }); }, file);
    await go('README.md');
    await editor.locator('.cm-content').waitFor();
    assert.ok(!(await tall(run)) && (await commit.isVisible()));
    await run.evaluate((e) => (e.mark = 'same'));
    await run.hover();
    await grow(run).click();
    await editor.waitFor({ state: 'hidden' });
    assert.ok((await tall(run)) && (await commit.isVisible()), '左边的还在');
    const width = (await box(run)).width;
    await stripe('Project');
    await files.waitFor();
    await commit.waitFor({ state: 'hidden' });
    assert.ok((await tall(run)) && Math.abs((await box(run)).width - width) < 3);
    await shot(page, 'max-run');

    // 换到 Git 仍是放大的；从项目里打开文件，编辑区自己回来，关掉以后又放大。
    await stripe('Git');
    await git.waitFor();
    assert.ok((await tall(git)) && !(await editor.isVisible()));
    await go('package.json');
    await editor.getByRole('tab', { name: 'package.json' }).waitFor();
    assert.ok(!(await tall(git)));
    await editor.locator('.cm-content:visible').click();
    await page.keyboard.press('Control+F4');
    await editor.waitFor({ state: 'hidden' });
    assert.ok(await tall(git));

    // 看不见的标签不会被关掉，先让出来。
    await files.locator('[role=tree]').focus();
    await page.keyboard.press('Control+F4');
    await editor.waitFor();
    assert.equal(await editor.getByRole('tab').count(), 1);

    // 放大左边的：中间整列让给它；点底部的就还原。
    await files.hover();
    await grow(files).click();
    await editor.waitFor({ state: 'hidden' });
    assert.ok((await box(files)).width > 1000 && !(await git.isVisible()));
    await stripe('Run');
    await run.waitFor();
    assert.ok((await editor.isVisible()) && (await box(files)).width < 700);
    assert.equal(await run.evaluate((e) => e.mark), 'same', '内容没有重新加载');
  }, { project: shop() }));
