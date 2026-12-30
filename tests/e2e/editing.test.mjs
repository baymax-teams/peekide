// 文件编辑：Markdown 预览、结构窗口、折叠、成对括号与补全。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const mod = process.platform === 'darwin' ? 'Meta' : 'Control';
const SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>';
const README = `---\ntitle: demo\n---\n# Shop\n\n![logo](img/a%20b.svg) ![badge](https://example.com/x.png)\n\nSee [bottom](#the-end) and [code](src/A.java#L3) <script>window.__hacked = 1</script><img src=x onerror="window.__hacked=1">\n\n${Array.from({ length: 80 }, (_, i) => `Paragraph ${i + 1}`).join('\n\n')}\n\n## The End\n`;
const JAVA = 'package demo;\n\npublic class A {\n    int size() {\n        return 1;\n    }\n\n    void run() {\n    }\n}\n';

const withFile = (name, file, fn) => {
  const dir = temp(name);
  for (const [p, t] of Object.entries({ 'README.md': README, 'img/a b.svg': SVG, 'src/A.java': JAVA })) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), t);
  }
  return open(async (page) => {
    await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
    await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
    await page.evaluate(async ([root, path]) => (await import('/src/features/search/nav.ts')).jump({ root, path }), [await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path), file]);
    await page.locator('[data-editor-active] .cm-content').waitFor();
    const text = () => page.evaluate(async () => {
      const { openFiles } = await import('/src/features/history/target.ts');
      return [...openFiles.values()].at(-1).handle.getText();
    });
    await fn({ page, dir, text });
  });
};

test('Markdown：预览、图片、链接、跟随滚动、切换显示方式', () =>
  withFile('编辑 预览', 'README.md', async ({ page }) => {
    const md = page.locator('.md');
    await md.getByRole('heading', { name: 'Shop' }).waitFor();
    await md.locator('img[alt=logo][src^="data:image/svg"]').waitFor();
    assert.equal(await md.locator('img[src^=http]').count(), 0, '不自动访问网络');
    assert.equal(await page.evaluate(() => window.__hacked), undefined);
    assert.equal(await md.locator('.md-meta').innerText(), 'title: demo');
    await page.locator('[data-editor-active] .cm-scroller').first().hover();
    await page.mouse.wheel(0, 1200);
    await until(() => md.evaluate((e) => e.scrollTop > 200), 'preview follows');
    await md.hover();
    await page.mouse.wheel(0, -5000);
    await until(() => page.locator('[data-editor-active] .cm-scroller').first().evaluate((e) => e.scrollTop < 60), 'editor follows');
    await md.getByText('bottom', { exact: true }).click();
    await until(() => md.evaluate((e) => e.scrollTop > 1000), 'anchor');
    await shot(page, 'markdown');

    await page.locator('[data-editor-active] .cm-content').click();
    await page.keyboard.press(`${mod}+Home`);
    await page.keyboard.type('X');
    await page.getByRole('button', { name: 'Preview Only' }).click();
    await page.locator('[data-editor-active] .cm-content').waitFor({ state: 'hidden' });
    await page.getByRole('button', { name: 'Editor Only' }).click();
    await md.waitFor({ state: 'detached' });
    await page.locator('[data-editor-active] .cm-content').click();
    await page.keyboard.press(`${mod}+z`);
    await until(async () => (await page.locator('[data-editor-active] .cm-line').first().innerText()) === '---', 'undo survives switching');
    await page.getByRole('button', { name: 'Editor and Preview' }).click();
    await md.getByText('code', { exact: true }).click();
    await page.locator('[data-editor-area] [role=tab][aria-selected=true]', { hasText: 'A.java' }).waitFor();
    await page.locator('.statusbar').getByText('3:1').waitFor();
  }));

test('滚轮一格走三行，平滑到位；系统关了动画（远程桌面里就是）也一样；可以关掉', { skip: process.platform === 'darwin' && 'macOS 用系统自己的滚动' }, () =>
  withFile('编辑 滚动', 'README.md', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.getByRole('button', { name: 'Editor Only' }).click();
    const scroller = page.locator('[data-editor-active] .cm-scroller').first();
    const line = await page.locator('[data-editor-active] .cm-line').nth(1).evaluate((e) => e.getBoundingClientRect().height);
    /** 滚一下，记下每一帧停在哪里。 */
    const wheel = async (dy) => {
      await scroller.evaluate((e) => {
        window.__tops = [e.scrollTop];
        const watch = () => (window.__tops.at(-1) !== e.scrollTop && window.__tops.push(e.scrollTop), (window.__watch = requestAnimationFrame(watch)));
        watch();
      });
      await scroller.hover();
      await page.mouse.wheel(0, dy);
      await page.waitForTimeout(700);
      return page.evaluate(() => (cancelAnimationFrame(window.__watch), window.__tops));
    };
    const down = await wheel(100);
    assert.ok(Math.abs(down.at(-1) - 3 * line) <= 1, `${down} / ${line}`);
    assert.ok(down.length >= 4, `中间有过渡：${down}`);
    const up = await wheel(-300);
    assert.equal(up.at(-1), 0);
    assert.ok(up.length >= 4, `${up}`);

    await page.evaluate(async () => (await import('/src/state/settings.ts')).setUiState('editor.smoothScrolling', false));
    const jump = await wheel(100);
    assert.equal(jump.length, 2, `一步到位：${jump}`);
    assert.ok(Math.abs(jump.at(-1) - 3 * line) <= 1);
  }));

test('Java：结构窗口跳转、折叠、成对括号、补全、复制行', () =>
  withFile('编辑 辅助', 'src/A.java', async ({ page, text }) => {
    await action(page, 'toolWindow.structure');
    const tree = page.locator('[data-tool-window=structure]');
    await tree.getByRole('treeitem').filter({ hasText: 'run' }).dblclick();
    await page.locator('.statusbar').getByText('8:10').waitFor();
    await action(page, 'go.structure');
    await page.locator('.lpopup input').waitFor();
    await page.keyboard.type('siz');
    await page.keyboard.press('Enter');
    await page.locator('.statusbar').getByText('4:9').waitFor();
    await until(() => tree.locator('[role=treeitem][aria-selected=true]').innerText().then((t) => t.includes('size')), 'follows caret');

    // 光标在方法里：折叠后只剩一行，再展开。
    await page.keyboard.press('End');
    await page.keyboard.press(process.platform === 'darwin' ? 'Meta+Alt+[' : 'Control+Shift+[');
    await page.locator('.ce-folded').waitFor();
    await page.locator('.ce-folded').click();
    await page.locator('.ce-folded').waitFor({ state: 'detached' });

    await page.keyboard.press('Enter');
    await page.keyboard.type('siz');
    await page.locator('.cm-tooltip-autocomplete li', { hasText: 'size' }).waitFor();
    // 列表刚弹出的 75 毫秒内按键不算确认，防止误触。
    await page.waitForTimeout(150);
    await page.keyboard.press('Tab');
    await page.keyboard.type('(1');
    assert.match(await text(), /\{\n +size\(1\)\n/);
    await shot(page, 'editing');
    await page.keyboard.press(`${mod}+d`);
    assert.match(await text(), /\n +size\(1\)\n +size\(1\)\n/);
    await action(page, 'editor.collapseAll');
    await page.locator('.ce-folded').first().waitFor();
  }));
