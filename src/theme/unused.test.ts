/** 没人用的图标与颜色不留：图标每次启动都要载入；用了却没定义的颜色，界面上就是一块空白。 */
import fs from 'node:fs';
import { expect, it } from 'vitest';

const list = (dir: string, want: RegExp, skip = /\.test\./) => (fs.readdirSync(dir, { recursive: true }) as string[]).filter((f) => want.test(f) && !skip.test(f)).map((f) => fs.readFileSync(`${dir}/${f}`, 'utf8')).join('\n');
const names = (re: RegExp, s: string) => new Set([...s.matchAll(re)].map((m) => m[1] ?? m[2]));
const code = list('src', /\.tsx?$/);

it('每个图标都有地方用', () => {
  const all = [...new Set(fs.readdirSync('src/ui/icons').filter((f) => f.endsWith('.svg')).map((f) => f.replace(/(_dark)?\.svg$/, '')))];
  // 名字写在引号里，或者是对象的键；也有拼出来的（`checkBox${…}`、`${名字}Inactive`），按写死的那几段去对。
  const used = names(/['"`]([\w-]+)['"`]|(\b\w+)\s*:/g, code + list('crates/core/src', /\.rs$|extension\.json$/));
  const built = [...names(/`((?:\w|\$\{(?:[^`{}]|\{[^{}]*\})*\})+)`/g, code)].filter((t) => /\$\{/.test(t) && /[A-Za-z]{4}/.test(t.replace(/\$\{.*?\}/g, ' ')));
  const like = built.map((t) => new RegExp(`^${t.replace(/\$\{(?:[^`{}]|\{[^{}]*\})*\}/g, '\\w*')}$`));
  for (const n of all) if (like.some((r) => r.test(n))) used.add(n);
  expect(all.filter((n) => !used.has(n))).toEqual([]);
});

it('颜色变量：定义了的都有地方用，用了的都有定义', () => {
  const css = list('src', /\.css$/);
  const defined = names(/(?<![\w-])(--[\w-]+)\s*:/g, css);
  expect(defined.size).toBeGreaterThan(100);
  const used = names(/(?<![\w-])(--[\w-]+)(?![\w-]|\s*:)/g, css + code);
  // 名字带编号或种类的，程序里只写了前一半；语法颜色由 language.ts 的 v() 拼成。
  const parts = [...names(/(--[a-z]+(?:-[a-z]+)*-)\$\{/g, code)].filter((p) => p !== '--syn-');
  const built = (n: string) => parts.some((p) => n.startsWith(p));
  for (const m of code.matchAll(/\bv\('([\w-]+)'(?:, '([\w-]+)')?\)/g)) for (const n of m.slice(1)) if (n) used.add(`--syn-${n}`);
  expect([...defined].filter((n) => !used.has(n) && !built(n))).toEqual([]);
  // 由程序写到元素上的。
  const set = names(/(?<![\w-])(--[\w-]+)/g, code);
  expect([...names(/var\(\s*(--[\w-]+)(?=\s*\))/g, css)].filter((n) => !defined.has(n) && !set.has(n) && !built(n))).toEqual([]);
});
