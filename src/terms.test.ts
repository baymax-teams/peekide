/** 同一个东西只有一种中文叫法。`标签` 只指编辑区、窗口里的标签页，Git 的 tag 叫“标记”。 */
import fs from 'node:fs';
import { expect, it } from 'vitest';

const TEXT = String.raw`(?:'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)"|\x60((?:[^\x60\\]|\\.)*)\x60)`;
const PAIRS = [new RegExp(`(?<=[{,\\s])'([A-Za-z][^'\\n]*)'()(): '([^'\\n]*[\\u4e00-\\u9fff][^'\\n]*)'()()`, 'g'), new RegExp(`\\btr\\(\\s*${TEXT},\\s*${TEXT}`, 'g'), new RegExp(`\\b(?:en|text): ${TEXT}, zh: ${TEXT}`, 'g')];
const TABLE = [new RegExp(`^  ${TEXT}: ${TEXT},\\r?$`, 'gm')];
/** [英文里有, 中文里不该有, 该写成] */
const TERMS: [RegExp, RegExp, string][] = [
  [/\btags?\b(?!.*\btabs?\b)/i, /标签(?!页)/, '标记'],
  [/check(ed|ing)? ?out/i, /检出/, '签出'],
  [/cherry-?pick/i, /优选/, '拣选'],
  [/./, /远端/, '远程'],
  [/./, /您/, '你'],
  [/project/i, /工程/, '项目'],
  [/unchanged/i, /未变更/, '未更改'],
  [/./, /[\u4e00-\u9fff”）]:(\s|$|\\n|\$)/, '全角冒号'],
];

it('术语一致', () => {
  const wrong: string[] = [];
  let n = 0;
  for (const f of fs.readdirSync('src', { recursive: true }) as string[]) {
    if (!/\.tsx?$/.test(f) || /\.test\.|Gallery|demo/.test(f)) continue;
    const s = fs.readFileSync(`src/${f}`, 'utf8');
    for (const re of f.endsWith('errorText.ts') ? TABLE : PAIRS) {
      for (const m of s.matchAll(re)) {
        const [en, zh] = [m[1] ?? m[2] ?? m[3], m[4] ?? m[5] ?? m[6]];
        n++;
        for (const [has, not, want] of TERMS) if (has.test(en) && not.test(zh)) wrong.push(`${f}: ${zh}（${want}）`);
      }
    }
  }
  expect(n).toBeGreaterThan(4000);
  expect(wrong).toEqual([]);
});
