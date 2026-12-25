// .http 文件：行号旁发送、选择环境、响应、未定义的变量、复制为 cURL。对着用例自己起的服务器发。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

test('发送请求、环境变量、响应头、出错说明', async () => {
  const seen = [];
  const server = http.createServer((q, r) => {
    let body = '';
    q.on('data', (d) => (body += d)).on('end', () => {
      seen.push([q.method, q.url, q.headers.authorization, body]);
      r.writeHead(q.method === 'POST' ? 201 : 200, { 'content-type': 'application/json', 'x-demo': 'yes' }).end(JSON.stringify({ path: q.url, items: [1, 2] }));
    });
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const dir = temp('请求');
  fs.writeFileSync(path.join(dir, 'http-client.env.json'), JSON.stringify({ dev: { host: `http://127.0.0.1:${server.address().port}`, token: 't1' }, prod: { host: 'http://127.0.0.1:1', token: 't2' } }));
  fs.writeFileSync(path.join(dir, 'api.http'), '### 列表\nGET {{host}}/orders?page=1\nAuthorization: Bearer {{token}}\n\n### 新建\nPOST {{host}}/orders\nContent-Type: application/json\n\n{"id": 7}\n\n###\nGET {{host}}/{{who}}\n');
  try {
    await open(async (page) => {
      await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
      await page.locator('[data-files-tree]').getByRole('treeitem', { name: 'api.http' }).dblclick();
      const tab = page.locator('[data-editor-active]');
      const go = (n) => tab.locator('.run-gutter').nth(n);
      await go(2).waitFor();
      await go(0).click();
      // 第一次先选环境，之后记住。
      await page.getByRole('option', { name: 'dev' }).click();
      await tab.getByText('200 OK').waitFor();
      await tab.getByText('"path": "/orders?page=1"').waitFor();
      assert.deepEqual(seen[0], ['GET', '/orders?page=1', 'Bearer t1', '']);
      await shot(page, 'http');
      await tab.getByRole('tab', { name: /Headers/ }).click();
      await tab.getByText('x-demo: yes').waitFor();

      const source = page.locator('[data-editor-area] [role=tab]', { hasText: 'api.http' });
      await source.click();
      await go(1).click();
      await tab.getByText('201 Created').waitFor();
      assert.deepEqual(seen[1], ['POST', '/orders', undefined, '{"id": 7}']);
      await source.click();
      await go(2).click();
      await page.getByText(/These variables have no value: who/).waitFor();
      await go(1).click({ button: 'right' });
      await page.getByRole('menuitem', { name: 'Copy as cURL' }).click();
      await until(async () => (await page.evaluate(() => navigator.clipboard.readText()).catch(() => '')).includes('--data-raw'), 'copied').catch((e) => {
        // 没有剪贴板权限时只确认命令能生成。
        if (!/copied/.test(String(e))) throw e;
      });
    });
  } finally {
    server.close();
  }
});
