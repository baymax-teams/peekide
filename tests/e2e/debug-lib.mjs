// 调试用例共用的操作：打开文件、点行号旁加断点、等停下、按名字找变量。
import { until } from './shell-lib.mjs';

export const mac = process.platform === 'darwin';
/** 打开目录与文件，返回操作编辑器和调试窗口的函数。 */
export async function start(page, dir, file) {
  await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
  await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
  const root = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path);
  const show = (f) => page.evaluate(async ([root, path]) => (await import('/src/features/search/nav.ts')).jump({ root, path }), [root, f]);
  await show(file);
  const editor = page.locator('[data-editor-active]');
  const line = (n) => editor.locator('.cm-line').nth(n - 1);
  const win = page.locator('[data-tool-window=debug]');
  await line(1).waitFor();
  return {
    show, editor, line, win,
    gutter: async (n) => {
      // 调试窗口打开后编辑器变矮，靠下的行可能被挡住。
      await line(n).scrollIntoViewIfNeeded();
      let b, g;
      // 编辑器正好重画时量不到位置，再量一次。
      await until(async () => ([b, g] = [await line(n).boundingBox(), await editor.locator('.dbg-gutter').first().boundingBox()]) && b && g, `line ${n} drawn`, 8000);
      await page.mouse.click(g.x + 7, b.y + b.height / 2);
    },
    stop: (n) => until(async () => (await editor.locator('.dbg-line').count()) && (await line(n).evaluate((e) => e.classList.contains('dbg-line'))), `stopped at ${n}`, 25000),
    value: (name) => win.getByRole('treeitem').filter({ has: page.locator('.dbg-name', { hasText: new RegExp(`^${name.replace(/[.()[\]+*{}$`]/g, '\\$&')}$`) }) }).first(),
  };
}
export const debug = (page) => page.keyboard.press(mac ? 'Control+d' : 'Shift+F9');
