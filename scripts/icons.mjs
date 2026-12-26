/**
 * 由 design/icon.svg 与 design/icon-small.svg 生成全部图标。改了设计之后运行一次，产物随仓库提交。
 *   PW_EXE=<Chrome 路径> node scripts/icons.mjs
 */
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from '@playwright/test';

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const ICONS = path.join(ROOT, 'src-tauri/icons');
const svg = (n) => fs.readFileSync(path.join(ROOT, 'design', n), 'utf8');
const [large, small] = [svg('icon.svg'), svg('icon-small.svg')];
// Windows 任务栏与标题栏不需要 macOS 那样的留白。
const tight = large.replace('viewBox="0 0 1024 1024"', 'viewBox="76 76 872 872"');

const browser = await chromium.launch({ executablePath: process.env.PW_EXE });
const page = await browser.newPage();
async function png(source, size) {
  await page.setViewportSize({ width: size, height: size });
  await page.setContent(`<style>html,body{margin:0;background:transparent}svg{display:block;width:${size}px;height:${size}px}</style>${source}`);
  return page.screenshot({ omitBackground: true });
}

/** ICO：文件头 + 每张图 16 字节的目录项 + PNG 数据。 */
function ico(images) {
  const head = Buffer.alloc(6 + 16 * images.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(images.length, 4);
  let at = head.length;
  images.forEach(({ size, data }, i) => {
    const o = 6 + 16 * i;
    head.writeUInt8(size % 256, o);
    head.writeUInt8(size % 256, o + 1);
    head.writeUInt16LE(1, o + 4);
    head.writeUInt16LE(32, o + 6);
    head.writeUInt32LE(data.length, o + 8);
    head.writeUInt32LE(at, o + 12);
    at += data.length;
  });
  return Buffer.concat([head, ...images.map((x) => x.data)]);
}

const full = await png(large, 1024);
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'slimstudio-icons-'));
fs.writeFileSync(path.join(tmp, 'icon.png'), full);
execFileSync(process.execPath, [path.join(ROOT, 'node_modules/@tauri-apps/cli/tauri.js'), 'icon', path.join(tmp, 'icon.png'), '-o', path.join(tmp, 'out')], { stdio: 'ignore' });
fs.copyFileSync(path.join(tmp, 'out/icon.icns'), path.join(ICONS, 'icon.icns'));
fs.rmSync(tmp, { recursive: true });

const put = (file, data) => fs.writeFileSync(path.join(ROOT, file), data);
put('src-tauri/icons/icon.png', await png(large, 512));
put('src-tauri/icons/32x32.png', await png(small, 32));
put('src-tauri/icons/128x128.png', await png(large, 128));
put('src-tauri/icons/128x128@2x.png', await png(large, 256));
put('docs/images/logo.png', await png(tight, 256));
const images = [];
for (const size of [16, 20, 24, 32, 40, 48, 64, 128, 256]) images.push({ size, data: await png(size <= 32 ? small : tight, size) });
put('src-tauri/icons/icon.ico', ico(images));
await browser.close();
