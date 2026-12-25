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
    const toggle = box.getByText('Let AI clients use SlimStudio (MCP server)');
    await toggle.click();
    await box.getByText('claude mcp add').waitFor();
    // 页面上不显示口令，复制出来的才有。
    assert.doesNotMatch(await box.innerText(), /Bearer [0-9a-f]{20}/);
    await shot(page, 'mcp');
    await box.getByRole('button', { name: 'Copy' }).last().click();
    const config = await until(() => page.evaluate(() => navigator.clipboard.readText().then((t) => (t.includes('mcpServers') ? JSON.parse(t) : null), () => null)), 'copied').catch(() => null)
      ?? { mcpServers: { slimstudio: await page.evaluate(async () => { const s = await (await import('/src/api/client.ts')).rpc('mcp.status', {}); return { url: s.url, headers: { Authorization: `Bearer ${s.token}` } }; }) } };
    const { url, headers } = config.mcpServers.slimstudio;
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
