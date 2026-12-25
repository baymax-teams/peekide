import { expect, it } from 'vitest';
import { splitLine, toRanges } from './QuickOpen';
import { NavHistory } from './nav';
import { pushRecent } from './recent';

const at = (path: string, line = 0) => ({ file: { root: 'r', path }, line });

it('后退与前进', () => {
  const h = new NavHistory();
  h.leave(at('a', 10));
  h.leave(at('b', 5));
  expect(h.go(-1, at('c'))).toEqual(at('b', 5));
  expect(h.go(-1, at('b', 5))).toEqual(at('a', 10));
  expect(h.go(-1, at('a', 10))).toBeNull();
  expect(h.go(1, at('a', 10))).toEqual(at('b', 5));
  expect(h.go(1, at('b', 5))).toEqual(at('c'));
  h.go(-1, at('c'));
  h.leave(at('b', 5));
  expect(h.canGo(1)).toBe(false);
});

it('同一处附近只记一次，且不会原地后退', () => {
  const h = new NavHistory();
  h.leave(at('a', 1));
  h.leave(at('a', 3));
  expect(h.go(-1, at('a', 4))).toBeNull();
});

it('文件名后的行号', () => {
  expect(splitLine('Foo.java:12')).toEqual({ name: 'Foo.java', line: 11 });
  expect(splitLine('Foo.java(12)')).toEqual({ name: 'Foo.java', line: 11 });
  expect(splitLine('src/a.ts:3:14')).toEqual({ name: 'src/a.ts', line: 2 });
  expect(splitLine('a:b')).toEqual({ name: 'a:b' });
  expect(splitLine(':12')).toEqual({ name: ':12' });
});

it('命中区间与最近文件', () => {
  expect(toRanges([0, 1, 4, 5, 9])).toEqual([[0, 2], [4, 6], [9, 10]]);
  expect(pushRecent([{ root: 'r', path: 'a' }, { root: 'r', path: 'b' }], { root: 'r', path: 'b' }).map((f) => f.path)).toEqual(['b', 'a']);
});
