// 滚动条：编辑区竖的只有自绘的一条，横的只在内容放不下时出现。自动化的浏览器默认藏起系统滚动条，这里要显示出来。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { launchChromium, startEnv } from './env.mjs';
import { until } from './shell-lib.mjs';

let env, browser;
before(async () => {
  [env, browser] = await Promise.all([startEnv({ noBuild: !!process.env.PEEKIDE_NO_BUILD }), launchChromium({ scrollbars: true })]);
});
after(async () => {
  await browser?.close();
  await env?.stop();
});

const long = Array.from({ length: 200 }, (_, i) => `const value${i} = ${i}; ${i % 9 ? '' : '// ' + 'long '.repeat(80)}`).join('\n') + '\n';

for (const platform of ['windows', 'macos'])
  test(`编辑器、差异、终端的滚动条不重复（${platform}）`, async () => {
    const root = path.join(env.demo, 'shop-app');
    fs.writeFileSync(path.join(root, 'long.ts'), long);
    fs.writeFileSync(path.join(root, 'short.ts'), 'const a = 1;\n');
    const page = await browser.newPage({ viewport: { width: 1283, height: 801 } });
    const url = new URL(env.url);
    url.searchParams.set('project', root);
    url.searchParams.set('platform', platform);
    await page.goto(url.href);
    await until(() => page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().repos.length > 0), 'project');
    /** 每个可见编辑器：系统竖条、系统横条占多宽，自绘的滑块在不在。 */
    const bars = (within) =>
      page.evaluate(
        (within) =>
          [...document.querySelectorAll(`${within} .cm-scroller`)]
            .filter((e) => e.checkVisibility())
            .map((e) => ({ native: e.offsetWidth - e.clientWidth, across: e.offsetHeight - e.clientHeight > 0, own: [...e.closest('.cm-editor').querySelectorAll('.ged-thumb')].filter((t) => t.offsetHeight).length })),
        within,
      );
    const file = async (name) => {
      await page.evaluate(async (ref) => (await import('/src/services.ts')).services.openFile({ ref }), { kind: 'worktree', root, path: name });
      await page.getByRole('tab', { name, selected: true }).waitFor();
    };
    const same = (within, want, msg) => until(async () => JSON.stringify(await bars(within)) === JSON.stringify(want), msg).catch(async () => assert.deepEqual(await bars(within), want, msg));

    await file('long.ts');
    await same('[data-editor-active]', [{ native: 0, across: true, own: 1 }], 'long file');
    await file('short.ts');
    await page.locator('[data-editor-active] .cm-line').first().click();
    // 左侧面板的宽度带小数时，当前行的底色也不能撑出横条。
    for (const w of [1283, 1291, 1302, 1317]) {
      await page.setViewportSize({ width: w, height: 801 });
      await same('[data-editor-active]', [{ native: 0, across: false, own: 0 }], `short file at ${w}`);
    }

    await page.evaluate(async ([l]) => {
      const side = (text) => ({ ref: { kind: 'text', text }, title: 'T' });
      (await import('/src/services.ts')).services.openDiff({ key: 'bars', title: 'bars', index: 0, files: [{ root: '', path: 'long.ts', status: 'modified', left: side(l), right: side(l.replace('value5 ', 'other5 ')) }] });
    }, [long]);
    await page.locator('.diff-side-body .cm-line').first().waitFor();
    await same('.diff-side-body', Array(2).fill({ native: 0, across: true, own: 1 }), 'both sides of a diff');

    await page.evaluate(async (cwd) => (await import('/src/services.ts')).services.openTerminal(cwd), root);
    await page.locator('.term .xterm-viewport').last().waitFor();
    assert.equal(await page.locator('.term .xterm-viewport').last().evaluate((e) => e.offsetWidth - e.clientWidth), 0, 'terminal');
    await page.close();
  });
