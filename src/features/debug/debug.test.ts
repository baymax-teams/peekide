import { expect, it } from 'vitest';
import type { DebugVar } from '@/api/contract';
import { inlineValues, pathAt } from './editor';
import { canDebug } from './store';
import { buildVars, flatten } from './variables';

const v = (name: string, value: string, o: Partial<DebugVar> = {}): DebugVar => ({ name, value, type: 'T', kind: 'local', ...o });

it('行尾显示这一行提到的变量，跳过字段、字符串与注释', () => {
  const src = ['int total(int times) {', '  int r = qty * times; // r', '  log("r " + this.r + o.times);', '  return r;', '}'];
  const out = inlineValues(src, 0, 2, [v('times', '2', { kind: 'arg' }), v('r', '6'), v('qty', '3', { kind: 'field' })]);
  expect([...out]).toEqual([[0, 'times: 2'], [1, 'r: 6  times: 2']]);
  expect(inlineValues(src, 1, 1, [v('r', 'x'.repeat(99))]).get(1)).toBe(`r: ${'x'.repeat(60)}…`);
});

it('光标处的路径', () => {
  const at = (s: string, i: number) => pathAt(s, i)?.text ?? null;
  expect([at('a.bc.d + e', 3), at('a.bc.d + e', 5), at('a.bc.d + e', 9), at('foo(x)', 1), at('foo(x)', 4), at('12', 1), at('订单.id', 4)]).toEqual(['a.bc', 'a.bc.d', 'e', null, 'x', null, '订单.id']);
});

it('变量树：按需展开、变化标记、监视写法', () => {
  const top = [v('order', 'Order@1', { ref: 'obj:1' }), v('nums', 'int[2]', { ref: 'arr:5:0' })];
  const before = new Map([['/order', 'Order@1'], ['/order/qty', '3'], ['/nums', 'int[1]']]);
  let t = buildVars(top, new Map(), before);
  expect([t[0].children![0].loading, t[0].changed, t[1].changed]).toEqual([true, false, true]);
  t = buildVars(top, new Map([['/order', [v('qty', '4', { kind: 'field' }), v('items', 'size = 1', { kind: 'field', ref: 'list:2' })]], ['/order/items', [v('0', '"a"', { kind: 'element' })]], ['/nums', [v('0', '1', { kind: 'element' }), v('1 more', '', { kind: 'more', ref: 'arr:5:1' })]], ['/nums/more', [v('1', '2', { kind: 'element' })]]]), before);
  expect([t[0].children![0].changed, t[0].children![0].path, t[0].children![1].children![0].path]).toEqual([true, 'order.qty', 'order.items.get(0)']);
  expect(t[1].children!.map((n) => [n.v.name, n.path])).toEqual([['0', 'nums[0]'], ['1', 'nums[1]']]);
  expect(flatten(t).get('/order/qty')).toBe('4');
});

it('哪些配置能调试', () => {
  const c = (o: any) => canDebug(o);
  expect([c({ type: 'java' }), c({ type: 'npm' }), c({ type: 'maven', goals: ['clean', 'test'] }), c({ type: 'maven', goals: ['clean'] }), c({ type: 'maven', goals: ['org.x:spring-boot:run'] }), c({ type: 'gradle', tasks: [':app:bootRun'] }), c({ type: 'gradle', tasks: ['build'] })]).toEqual([true, false, true, false, true, true, false]);
});
