/**
 * 收集随程序分发的全部第三方库的许可原文，写成一个文件，打包时放进安装目录的 licenses 里。
 * MIT、BSD 这类许可要求随软件附上版权声明和原文，只写一句“见 Cargo.lock”不够。
 *   node scripts/licenses.mjs [输出文件，默认 target/licenses/libraries.txt]
 * 按当前系统收：各平台用到的库不同。打包配置（tauri.release.conf.json）引用这个文件，没有先运行它就打不成包。
 */
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const LICENSE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)/i;
const LINE = '='.repeat(80);

const clean = (text) => text.replace(/^\uFEFF/, '').replace(/\r\n/g, '\n').trim();
const textsIn = (dir) =>
  fs.readdirSync(dir, { withFileTypes: true })
    .filter((e) => e.isFile() && LICENSE_FILE.test(e.name))
    .map((e) => clean(fs.readFileSync(path.join(dir, e.name), 'utf8')))
    .filter(Boolean);

/**
 * 排成一篇：相同的原文只印一次，写明是哪些库的。自己没带原文的列出作者与地址，再附上对应许可的标准文本。
 * DSH 在线版的打包脚本也用它（list、standard 两个参数），要改先告诉那边。
 * list: { name, version, license, texts, authors?, home? }[]；standard: 许可代号 → 标准文本。
 */
export function render(list, standard = {}) {
  const unknown = list.filter((x) => !x.license && !x.texts.length);
  if (unknown.length) throw new Error(`查不到许可：${unknown.map((x) => x.name).join('、')}`);
  const groups = new Map();
  for (const x of list)
    for (const text of x.texts) {
      const key = text.replace(/\s+/g, ' ');
      const g = groups.get(key) ?? { text, users: new Set() };
      g.users.add(`${x.name} ${x.version} (${x.license ?? 'see text'})`);
      groups.set(key, g);
    }
  const block = (head, text) => `${LINE}\n${head}\n${LINE}\n\n${text}\n`;
  const out = [...groups.values()].map((g) => block([...g.users].sort().join('\n'), g.text));
  const bare = list.filter((x) => !x.texts.length).sort((a, b) => a.name.localeCompare(b.name));
  if (bare.length) {
    const lines = bare.map((x) => [`${x.name} ${x.version} (${x.license})`, x.authors, x.home].filter(Boolean).join(', '));
    out.push(block('These come without a licence file of their own. The licence they name applies', lines.join('\n')));
    const names = new Set(bare.flatMap((x) => x.license.split(/\s*(?:\/|\bOR\b|\bAND\b|\bWITH\b|[()])\s*/)).filter(Boolean));
    for (const n of [...names].sort()) {
      const same = list.find((x) => x.license === n && x.texts.length);
      if (standard[n]) out.push(block(`${n}, standard text`, standard[n]));
      else if (same) out.push(block(`${n}, as used by ${same.name}`, same.texts[0]));
      else if (!/\b(MIT|Apache-2\.0)\b/.test(bare.find((x) => x.license.includes(n)).license)) throw new Error(`没有 ${n} 的原文`);
    }
  }
  return out.join('\n');
}

/** 界面里的库：打进页面的只有 dependencies 这一支。 */
function npmPackages() {
  const { packages } = JSON.parse(fs.readFileSync(path.join(ROOT, 'package-lock.json'), 'utf8'));
  return Object.entries(packages)
    .filter(([p, v]) => p.startsWith('node_modules/') && !v.dev && !v.devOptional && !v.link)
    .filter(([p, v]) => fs.existsSync(path.join(ROOT, p)) || !v.optional)
    .map(([p, v]) => {
      const m = JSON.parse(fs.readFileSync(path.join(ROOT, p, 'package.json'), 'utf8'));
      const authors = typeof m.author === 'string' ? m.author : m.author?.name;
      return { name: m.name, version: m.version, license: m.license ?? v.license, authors, home: m.homepage, texts: textsIn(path.join(ROOT, p)) };
    });
}

/** 编译进程序的 crate：从 peekide 出发，只走正常依赖，不含只在编译、测试时用的。 */
function crates() {
  const host = /^host: (.+)$/m.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))[1];
  const meta = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked', '--filter-platform', host], { cwd: ROOT, encoding: 'utf8', maxBuffer: 1 << 29, stdio: ['ignore', 'pipe', 'inherit'] }));
  const packages = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const seen = new Set();
  const queue = [meta.packages.find((p) => p.name === 'peekide' && !p.source).id];
  while (queue.length) {
    const id = queue.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) queue.push(d.pkg);
  }
  return [...seen]
    .map((id) => packages.get(id))
    .filter((p) => p.source)
    .map((p) => ({ name: p.name, version: p.version, license: p.license, authors: p.authors.join(', '), home: p.repository ?? p.homepage, texts: textsIn(path.dirname(p.manifest_path)) }));
}

/** Rust 自带的许可文本：标准库要用，也拿来当标准文本。 */
function rustTexts() {
  const dir = path.join(execFileSync('rustc', ['--print', 'sysroot'], { encoding: 'utf8' }).trim(), 'share/doc/rust/licenses');
  return Object.fromEntries(fs.readdirSync(dir).filter((f) => f.endsWith('.txt')).map((f) => [f.slice(0, -4), clean(fs.readFileSync(path.join(dir, f), 'utf8'))]));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const out = path.resolve(process.argv[2] ?? path.join(ROOT, 'target/licenses/libraries.txt'));
  const standard = rustTexts();
  const version = execFileSync('rustc', ['-V'], { encoding: 'utf8' }).split(' ')[1];
  const std = { name: 'Rust standard library', version, license: 'MIT OR Apache-2.0', texts: [standard.MIT, standard['Apache-2.0']] };
  const [ui, rust] = [npmPackages(), crates()];
  if (ui.length < 20 || rust.length < 100) throw new Error(`收到的太少：界面 ${ui.length} 个，后端 ${rust.length} 个`);
  const text = `Licence texts of the libraries in PeekIDE\n\nEach text is printed once, below the names of the libraries it covers.\n\n${render([std, ...rust, ...ui], standard)}`;
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, text);
  console.log(`${path.relative(ROOT, out)}：界面 ${ui.length} 个，后端 ${rust.length + 1} 个，${Math.round(text.length / 1024)} KB；自己没带原文的 ${[...ui, ...rust].filter((x) => !x.texts.length).length} 个`);
}
