// 断点调试。需要本机有 JDK 11 以上，没有时跳过。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, button, dialog, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

const mac = process.platform === 'darwin';
let jdk = null;
before(async () => {
  await setup();
  const { sdks } = await env().rpc('sdk.list');
  jdk = sdks.find((s) => s.kind === 'java' && !s.version.startsWith('1.') && fs.existsSync(path.join(s.home, 'bin', process.platform === 'win32' ? 'jar.exe' : 'jar')))?.home ?? null;
});
after(teardown);

const SRC = `package demo;

import java.util.*;

public class Shop {
    int count = 0;

    int add(int n) {
        int next = count + n;
        count = next;
        return next;
    }

    public static void main(String[] args) throws Exception {
        Shop shop = new Shop();
        List<String> names = new ArrayList<>(Arrays.asList("cup", "pot"));
        for (int i = 1; i <= 3; i++) {
            shop.add(i);
        }
        System.out.println("total " + shop.count + names);
    }
}
`;
const exe = (n) => path.join(jdk, 'bin', process.platform === 'win32' ? `${n}.exe` : n);

test('在行号旁设断点、停下、单步、看变量、监视、改值、条件、继续', async (t) => {
  if (!jdk) return t.skip('没有 JDK');
  const dir = temp('调试 界面');
  fs.mkdirSync(path.join(dir, 'src/demo'), { recursive: true });
  fs.writeFileSync(path.join(dir, 'src/demo/Shop.java'), SRC);
  execFileSync(exe('javac'), ['-g', '-encoding', 'UTF-8', '-d', 'out', 'src/demo/Shop.java'], { cwd: dir });
  execFileSync(exe('jar'), ['cfe', 'shop.jar', 'demo.Shop', '-C', 'out', '.'], { cwd: dir });
  const { id } = await env().rpc('project.open', { path: dir });
  await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'shop', type: 'jar', jar: 'shop.jar', sdk: jdk } });
  const points = async () => (await env().rpc('debug.points', { project: id })).breakpoints.map((b) => b.line);
  await open(async (page) => {
    await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
    await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
    const root = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path);
    await page.evaluate(async (root) => (await import('/src/features/search/nav.ts')).jump({ root, path: 'src/demo/Shop.java' }), root);
    const editor = page.locator('[data-editor-active]');
    const line = (n) => editor.locator('.cm-line').nth(n - 1);
    const gutter = async (n, options) => {
      const b = await line(n).boundingBox();
      const g = await editor.locator('.dbg-gutter').first().boundingBox();
      await page.mouse.click(g.x + 7, b.y + b.height / 2, options);
    };
    await line(9).waitFor();

    // 断点跟着所在的行移动。
    await gutter(9);
    await until(async () => (await points()).join() === '8', 'set');
    await line(1).click();
    await page.keyboard.press(mac ? 'Meta+Home' : 'Control+Home');
    await page.keyboard.press('Enter');
    await until(async () => (await points()).join() === '9', 'moved');
    await page.keyboard.press(mac ? 'Meta+z' : 'Control+z');
    await until(async () => (await points()).join() === '8', 'moved back');
    // 行号传回来得慢，期间又改了一次：以编辑器里的位置为准。
    const slow = async (route) => {
      if (route.request().postDataJSON()?.cmd === 'debug.points') await new Promise((r) => setTimeout(r, 900));
      await route.continue().catch(() => {});
    };
    await page.route('**/rpc', slow);
    await page.keyboard.press('Enter');
    await until(async () => (await points()).join() === '9', 'moved again');
    await page.keyboard.press(mac ? 'Meta+z' : 'Control+z');
    await until(async () => (await points()).join() === '8', 'moved back despite the late reply');
    await page.waitForTimeout(1200);
    assert.deepEqual(await points(), [8]);
    await page.unroute('**/rpc', slow);

    await page.keyboard.press(mac ? 'Control+d' : 'Shift+F9');
    const win = page.locator('[data-tool-window=debug]');
    const stop = async (n) => {
      await until(async () => (await editor.locator('.dbg-line').count()) && (await line(n).evaluate((e) => e.classList.contains('dbg-line'))), `stopped at ${n}`, 20000);
    };
    const value = (name) => win.getByRole('treeitem').filter({ has: page.locator('.dbg-name', { hasText: new RegExp(`^${name.replace(/[.()[\]+*]/g, '\\$&')}$`) }) }).first();
    await stop(9);
    await value('n').getByText('1', { exact: true }).waitFor();
    await win.getByRole('option', { name: /add:9, Shop/ }).waitFor();
    await editor.locator('.dbg-inline', { hasText: 'n: 1' }).first().waitFor();

    // 焦点还在编辑器里，直接按 F8 单步。
    await page.keyboard.press('F8');
    await stop(10);
    await value('next').getByText('1', { exact: true }).waitFor();
    await win.locator('[data-debug-evaluate]').fill('count + next * 10');
    await page.keyboard.press('Enter');
    await value('count + next * 10').getByText('10', { exact: true }).waitFor();
    await value('this').dblclick();
    await value('count').getByText('0', { exact: true }).waitFor();
    await shot(page, 'debug');

    // 上一帧的变量；展开列表。
    await win.getByRole('option', { name: /main:18, Shop/ }).click();
    await stop(18);
    await value('names').dblclick();
    await value('0').getByText('"cup"').waitFor();
    await win.getByRole('option', { name: /add:10, Shop/ }).click();
    await stop(10);

    // 改值之后监视跟着变。
    await value('next').click();
    await page.keyboard.press('F2');
    await dialog(page).locator('input').fill('n + 41');
    await page.keyboard.press('Enter');
    // 偶尔等不到（2026-12-31 在流水线上见过一次），那时要看得到窗口里是什么。
    await value('count + next * 10').getByText('420', { exact: true }).waitFor().catch(async (e) => { throw new Error(`${e.message}\n${await win.innerText()}`); });

    // 鼠标停在变量上。
    const at = await line(10).getByText('next').first().boundingBox().catch(() => null) ?? (await line(10).boundingBox());
    await page.mouse.move(at.x + 5, at.y + 8);
    await page.mouse.move(at.x + 130, at.y + 9, { steps: 4 });

    // 条件写错时说明原因；写对后只在满足时停。
    await gutter(9, { button: 'right' });
    await page.getByRole('menuitem', { name: 'Edit Breakpoint…' }).click();
    await dialog(page).getByLabel('Condition:').fill('n ==');
    await button(page, 'OK').click();
    await dialog(page).getByText('A value is expected before the end').waitFor();
    await dialog(page).getByLabel('Condition:').fill('n == 3');
    await button(page, 'OK').click();
    await dialog(page).waitFor({ state: 'detached' });
    await action(page, 'debug.resume');
    await stop(9);
    await value('n').getByText('3', { exact: true }).waitFor();

    await win.getByRole('tab', { name: 'Console' }).click();
    await action(page, 'debug.resume');
    await win.getByText('total 47[cup, pot]').waitFor({ timeout: 15000 });
    await until(async () => (await env().rpc('debug.sessions', { project: id }))[0].phase === 'ended', 'ended');
    assert.equal(await editor.locator('.dbg-line').count(), 0);
    await gutter(9);
    await until(async () => !(await points()).length, 'removed');
  });
  await env().rpc('project.close', { project: id });
});
