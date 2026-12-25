import { expect, it } from 'vitest';
import type { CodeSymbol } from '@/api/contract';
import { outlineTree, symbolAt } from './StructureView';

const s = (name: string, depth: number, line = 0): CodeSymbol => ({ name, kind: 'class', line, column: 0, depth });

it('按层数还原，跳级的挂在最近的上级', () => {
  const t = outlineTree([s('a', 0), s('b', 1), s('c', 3), s('d', 1), s('b', 1), s('e', 0)]);
  const show = (l: readonly any[]): any => l.map((n) => (n.children ? { [n.symbol.name]: show(n.children) } : n.symbol.name));
  expect(show(t)).toEqual([{ a: [{ b: ['c'] }, 'd', 'b'] }, 'e']);
  const ids = t[0].children!.map((n) => n.id);
  expect(new Set(ids).size).toBe(3);
});

it('光标所在的一项', () => {
  const l = [s('a', 0, 2), s('b', 1, 5), s('c', 1, 9)];
  expect([symbolAt(l, 0), symbolAt(l, 5), symbolAt(l, 8), symbolAt(l, 99)]).toEqual([-1, 1, 1, 2]);
});
