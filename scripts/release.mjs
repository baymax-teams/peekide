/**
 * 发布流水线用到的几步，都可以在本机单独运行：
 *   node scripts/release.mjs check v0.3.0              各处版本号与标签一致、CHANGELOG 有这一版
 *   node scripts/release.mjs collect <bundle 目录> <输出目录> <系统-架构>
 *   node scripts/release.mjs manifest <目录> <版本>     生成 latest.json 与 SHA256SUMS
 *   node scripts/release.mjs notes <版本>              打印发布说明
 */
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const REPO = 'https://github.com/baymax-teams/slimstudio';
export const PLATFORMS = ['windows-x86_64', 'windows-aarch64', 'macos-x86_64', 'macos-aarch64', 'linux-x86_64'];
/** 更新清单 latest.json 里 macOS 只能叫 darwin（Tauri 的约定），其他地方一律写 macos。 */
const updaterKey = (platform) => platform.replace('macos', 'darwin');
const read = (p) => fs.readFileSync(path.join(ROOT, p), 'utf8').replace(/\r\n/g, '\n');

export function versions() {
  return {
    'Cargo.toml': /^\[workspace\.package\]\nversion = "([^"]+)"/m.exec(read('Cargo.toml'))?.[1],
    'package.json': JSON.parse(read('package.json')).version,
    'src-tauri/tauri.conf.json': JSON.parse(read('src-tauri/tauri.conf.json')).version,
  };
}

/** CHANGELOG 中某一版的正文：英文在前，`---` 之后是中文。 */
export function notes(version, text = read('CHANGELOG.md')) {
  const parts = text.split(/^## /m).slice(1);
  const mine = parts.find((p) => p.split('\n', 1)[0].trim().split(/\s/)[0] === version);
  if (!mine) throw new Error(`CHANGELOG.md has no section for ${version}`);
  return mine.slice(mine.indexOf('\n')).trim();
}

/**
 * 更新程序先找 `系统-架构-安装方式`，找不到再退回 `系统-架构`。
 * deb、rpm 必须单独列出，否则会拿 AppImage 去装。
 */
export function targets(file) {
  const name = /(windows|macos|linux)-(x86_64|aarch64)/.exec(file)?.[0];
  if (!name) return [];
  const m = updaterKey(name);
  if (/-setup\.exe$/.test(file)) return [m];
  if (/\.app\.tar\.gz$/.test(file)) return [m];
  if (/\.AppImage$/.test(file)) return [m];
  if (/\.deb$/.test(file)) return [`${m}-deb`];
  if (/\.rpm$/.test(file)) return [`${m}-rpm`];
  return [];
}

/** 下载页上按系统和架构一眼能认出来；两种 macOS 架构的更新包原本同名，也在这里分开。 */
export function publicName(file, version, platform) {
  const ext = /(-setup\.exe|\.app\.tar\.gz|\.AppImage|\.deb|\.rpm|\.dmg)(\.sig)?$/.exec(file);
  return ext && `SlimStudio_${version}_${platform}${ext[0]}`;
}

function walk(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = path.join(dir, e.name);
    // .app 是目录，里面的东西不单独发布。
    return e.isDirectory() ? (e.name.endsWith('.app') ? [] : walk(p)) : [p];
  });
}

export function collect(bundle, out, platform) {
  if (!PLATFORMS.includes(platform)) throw new Error(`unknown platform ${platform}`);
  const version = versions()['package.json'];
  fs.mkdirSync(out, { recursive: true });
  const done = [];
  for (const p of walk(bundle)) {
    const name = publicName(path.basename(p), version, platform);
    if (!name || done.includes(name)) continue;
    fs.copyFileSync(p, path.join(out, name));
    done.push(name);
  }
  return done.sort();
}

export function manifest(dir, version, text) {
  const files = walk(dir).filter((p) => !/(latest\.json|SHA256SUMS)$/.test(p));
  const platforms = {};
  for (const p of files.filter((f) => f.endsWith('.sig'))) {
    const file = path.basename(p, '.sig');
    for (const t of targets(file)) platforms[t] = { signature: fs.readFileSync(p, 'utf8').trim(), url: `${REPO}/releases/download/v${version}/${file}` };
  }
  const missing = [...PLATFORMS.map(updaterKey), 'linux-x86_64-deb', 'linux-x86_64-rpm'].filter((t) => !platforms[t]);
  if (missing.length) throw new Error(`no signed update for ${missing.join(', ')}`);
  const sums = files.filter((f) => !f.endsWith('.sig')).map((p) => `${createHash('sha256').update(fs.readFileSync(p)).digest('hex')}  ${path.basename(p)}`);
  return { latest: { version, notes: text ?? notes(version), pub_date: new Date().toISOString(), platforms }, sums: sums.sort((a, b) => a.slice(66).localeCompare(b.slice(66))).join('\n') + '\n' };
}

function main([cmd, ...a]) {
  if (cmd === 'check') {
    const want = a[0].replace(/^v/, '');
    const wrong = Object.entries(versions()).filter(([, v]) => v !== want);
    if (wrong.length) throw new Error(`tag is ${a[0]} but ${wrong.map(([f, v]) => `${f} says ${v}`).join(', ')}`);
    notes(want);
    console.log(`version ${want} ok`);
  } else if (cmd === 'collect') console.log(collect(...a).join('\n'));
  else if (cmd === 'notes') console.log(notes(a[0]));
  else if (cmd === 'manifest') {
    const { latest, sums } = manifest(a[0], a[1]);
    fs.writeFileSync(path.join(a[0], 'latest.json'), JSON.stringify(latest, null, 2) + '\n');
    fs.writeFileSync(path.join(a[0], 'SHA256SUMS'), sums);
    console.log(Object.keys(latest.platforms).join('\n'));
  } else throw new Error('usage: release.mjs check|collect|manifest|notes …');
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) main(process.argv.slice(2));
