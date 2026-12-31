import { expect, it } from 'vitest';
import type { DebugVar } from '@/api/contract';
import { inlineValues, pathAt } from './editor';
import { runTypes } from '@/features/run/text';
import { setExtensions } from '@/state/extensions';
import { useSettingsStore } from '@/state/settings';
import { canDebug, debugLanguage } from './store';
import { buildVars, flatten } from './variables';

const v = (name: string, value: string, o: Partial<DebugVar> = {}): DebugVar => ({ name, value, type: 'T', kind: 'local', ...o });

it('行尾显示这一行提到的变量，跳过字段、字符串与注释', () => {
  const src = ['int total(int times) {', '  int r = qty * times; // r', '  log("r " + this.r + o.times);', '  return r;', '}'];
  const out = inlineValues(src, 0, 2, [v('times', '2', { kind: 'arg' }), v('r', '6'), v('qty', '3', { kind: 'field' })]);
  expect([...out]).toEqual([[0, 'times: 2'], [1, 'r: 6  times: 2']]);
  expect(inlineValues(src, 1, 1, [v('r', 'x'.repeat(99))]).get(1)).toBe(`r: ${'x'.repeat(60)}…`);
  expect([...inlineValues(["s += n  # r 'n'", "print('n', s // 2)"], 0, 1, [v('n', '1'), v('s', '3'), v('r', '0')], 'python')]).toEqual([[0, 's: 3  n: 1'], [1, 's: 3']]);
  expect([...inlineValues(["fn f<'a>(x: &'a str, c: char) {", "  if c == 'x' { g(x) } // c"], 0, 1, [v('x', '"q"'), v('c', "'x'"), v('a', '0')], 'rust')]).toEqual([[0, `x: "q"  c: 'x'`], [1, `c: 'x'  x: "q"`]]);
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

it('调试器给出路径时照用，没给的不硬拼', () => {
  const t = buildVars([v('a', '{…}', { ref: 'obj\t1\ta', path: 'a' }), v('closure', '', { kind: 'scope', ref: 'scope\t2' })], new Map([['/a', [v('x-y', '1', { kind: 'field', path: 'a["x-y"]' }), v('PromiseState', '"pending"', { kind: 'field' })]], ['/closure', [v('big', '1', { path: 'big' })]]]), new Map());
  expect([t[0].path, ...t[0].children!.map((n) => n.path), t[1].path, t[1].children![0].path]).toEqual(['a', 'a["x-y"]', undefined, undefined, 'big']);
});

it('哪些配置能调试', () => {
  const c = (o: any) => canDebug(o);
  expect([c({ type: 'node' }), c({ type: 'python' }), c({ type: 'npm', script: 'dev' }), c({ type: 'npm', command: 'test' }), c({ type: 'go' }), c({ type: 'go', command: 'test' }), c({ type: 'cargo' }), c({ type: 'cargo', command: 'test' }), c({ type: 'cargo', command: 'clippy' }), c({ type: 'shell' })]).toEqual([true, true, true, true, true, true, true, true, false, false]);
  expect([c({ type: 'java' }), c({ type: 'npm', command: 'install' }), c({ type: 'maven', goals: ['clean', 'test'] }), c({ type: 'maven', goals: ['clean'] }), c({ type: 'maven', goals: ['org.x:spring-boot:run'] }), c({ type: 'gradle', tasks: [':app:bootRun'] }), c({ type: 'gradle', tasks: ['build'] })]).toEqual([true, false, true, false, true, true, false]);
});

it('由清单说明的语言和类型：问登记表，不写死', () => {
  const run = { name: 'Demo', icon: null, project: null, summary: null, ready: null, controls: [], gutter: [], results: null };
  const fields = [{ key: 'mode', kind: 'select' as const, label: 'Mode', more: false, ask: false, options: ['debug', 'release'] }];
  expect([debugLanguage('a/x.dem'), canDebug({ type: 'demo' } as any)]).toEqual([null, false]);
  setExtensions([{ id: 'a.demo', version: '1', name: 'Demo', description: '', icons: {}, files: [], projects: [], sdks: [], tests: [], skipped: [], debuggers: [{ id: 'dem', name: 'Dem', files: ['*.dem'] }], servers: [], runs: [{ ...run, type: 'demo', fields, debug: { if: 'mode', is: ['debug'] } }, { ...run, type: 'demoTest', fields: [], debug: { is: [] } }, { ...run, type: 'plain', fields: [], debug: null }] }]);
  expect([debugLanguage('a/x.dem'), debugLanguage('a/x.py'), debugLanguage('a/x.txt')]).toEqual(['dem', 'python', null]);
  expect([{ type: 'demo' }, { type: 'demo', mode: 'release' }, { type: 'demoTest' }, { type: 'plain' }].map((c) => canDebug(c as any))).toEqual([true, false, true, false]);
  // 关掉的语言：不能打断点，新建配置时不列；项目用得上的类型排在前面。
  expect(runTypes(['go', 'shell']).slice(0, 5)).toEqual(['demo', 'demoTest', 'plain', 'go', 'shell']);
  useSettingsStore.setState({ settings: { languages: { servers: [], idleMinutes: 15, off: ['a.demo', 'go'] } } as any });
  expect([debugLanguage('a/x.dem'), debugLanguage('a/x.go'), debugLanguage('a/x.py')]).toEqual([null, null, 'python']);
  expect(runTypes(['go'])).toEqual(['java', 'jar', 'maven', 'gradle', 'npm', 'node', 'python', 'cargo', 'shell', 'compound']);
  useSettingsStore.setState({ settings: null });
  setExtensions([]);
});
