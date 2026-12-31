// @vitest-environment node
import { expect, it } from 'vitest';
import { render } from './licenses.mjs';

const lib = (name, license, texts = [], more = {}) => ({ name, version: '1.0.0', license, texts, ...more });

it('相同的原文只印一次，写明是哪些库的', () => {
  const t = render([lib('b', 'MIT', ['Copyright X\n\nfree']), lib('a', 'MIT', ['Copyright X\nfree']), lib('c', 'MIT', ['Copyright Y\nfree'])]);
  expect(t.match(/Copyright X/g)).toHaveLength(1);
  expect(t).toContain('a 1.0.0 (MIT)\nb 1.0.0 (MIT)');
  expect(t).toContain('Copyright Y');
});

it('自己没带原文的列出作者与地址，附上标准文本；一点也查不到的报错', () => {
  const t = render([lib('a', '(MIT OR Apache-2.0) AND Zlib', [], { authors: 'Someone', home: 'https://a.example' })], { MIT: 'mit text', Zlib: 'zlib text', ISC: 'isc text' });
  expect(t).toContain('a 1.0.0 ((MIT OR Apache-2.0) AND Zlib), Someone, https://a.example');
  expect([t.includes('mit text'), t.includes('zlib text'), t.includes('isc text')]).toEqual([true, true, false]);
  // 没有标准文本的，借用按同一种许可、带了原文的库。
  expect(render([lib('a', 'MPL-2.0'), lib('b', 'MPL-2.0', ['mpl text'])])).toContain('MPL-2.0, as used by b');
  expect(() => render([lib('a', 'Odd-1.0')])).toThrow('Odd-1.0');
  expect(() => render([lib('odd', undefined)])).toThrow('odd');
});
