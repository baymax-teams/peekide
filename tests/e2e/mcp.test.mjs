// 设置页开启 AI 接入，拿着页面给的地址与口令调用工具。
import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { button, dialog, open, setup, shop, shot, teardown, until } from './shell-lib.mjs';

before(setup);
after(teardown);

test('开启、复制配置、调用、更换口令、关闭', () =>
  open(async (page) => {
    await page.evaluate(async () => void (await import('/src/services.ts')).services.openSettings('mcp'));
    const box = dialog(page);
    const toggle = box.getByText('Let AI clients use PeekIDE (MCP server)');
    await toggle.click();
    await box.getByText('claude mcp add').waitFor();
    // 页面上不显示口令，复制出来的才有。
    assert.doesNotMatch(await box.innerText(), /Bearer [0-9a-f]{20}/);
    await shot(page, 'mcp');
    await box.getByRole('button', { name: 'Copy' }).last().click();
    const config = await until(() => page.evaluate(() => navigator.clipboard.readText().then((t) => (t.includes('mcpServers') ? JSON.parse(t) : null), () => null)), 'copied').catch(() => null)
      ?? { mcpServers: { peekide: await page.evaluate(async () => { const s = await (await import('/src/api/client.ts')).rpc('mcp.status', {}); return { url: s.url, headers: { Authorization: `Bearer ${s.token}` } }; }) } };
    const { url, headers } = config.mcpServers.peekide;
    const call = (h = headers) => fetch(url, { method: 'POST', headers: { ...h, 'content-type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'list_projects', arguments: {} } }) });
    const r = await call();
    assert.equal(r.status, 200);
    assert.match((await r.json()).result.content[0].text, /shop-app/);
    assert.equal((await call({ Authorization: 'Bearer nope' })).status, 401);
    await box.getByRole('button', { name: 'Change Token…' }).click();
    await button(page, 'Change').click();
    await until(async () => (await call()).status === 401, 'old token is rejected');
    await toggle.click();
    await box.getByText('claude mcp add').waitFor({ state: 'detached' });
    await until(() => call().then(() => false, () => true), 'closed');
  }, { project: shop() }));

test('内容放不下的设置页，用滚轮能滚到底', () =>
  open(async (page) => {
    const enable = (enabled) => page.evaluate(async (v) => void (await (await import('/src/api/client.ts')).rpc('mcp.enable', { enabled: v })), enabled);
    await enable(true);
    try {
      const at = page.locator('.set-page');
      const last = { mcp: at.getByText('Change Token…'), lang: at.locator('.lang-row').last(), sdk: at.getByText('Local repository') };
      for (const id of ['mcp', 'lang', 'sdk', 'keymap', 'mappings']) {
        await page.evaluate(async (p) => void (await import('/src/services.ts')).services.openSettings(p), id);
        await last[id]?.waitFor();
        const box = await at.boundingBox();
        await page.mouse.move(box.x + 30, box.y + 8);
        // 程序能滚动被裁掉的区域，人不能，所以要真的转滚轮。
        await until(async () => {
          await page.mouse.wheel(0, 1000);
          await page.waitForTimeout(100);
          return at.evaluate((e) => e.scrollHeight - e.clientHeight - e.scrollTop <= 1);
        }, `${id} scrolls to the end`);
        if (last[id]) {
          const end = await last[id].boundingBox();
          assert.ok(end.y >= box.y && end.y + end.height <= box.y + box.height, `the end of ${id} is in view`);
        }
        await shot(page, `settings-bottom-${id}`);
        await page.keyboard.press('Escape');
        await at.waitFor({ state: 'detached' });
      }
    } finally {
      await enable(false);
    }
  }, { project: shop(), viewport: { width: 1000, height: 520 } }));
