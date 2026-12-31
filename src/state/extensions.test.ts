import fs from 'node:fs';
import { beforeAll, expect, it } from 'vitest';
import type { Extension, RunConfig, TestSuite } from '@/api/contract';
import { clean, problem, sections } from '@/features/run/fields';
import { findLinks } from '@/features/run/links';
import { rerunFailed } from '@/features/run/tests';
import { isKnown, runTypes, summary, typeIcon, typeTitle } from '@/features/run/text';
import { kindIcon, kindTitle, sdkKinds } from '@/features/sdk/model';
import { fileIcon } from '@/ui/Icon';
import { matchesName, maybeRunnable, setExtensions, useFoundProjects } from './extensions';

const DIR = 'crates/core/src/modules/ext/builtin';
/** 自带的清单，补成后端给界面的样子。 */
const builtin = fs.readdirSync(DIR, { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => {
  const m = JSON.parse(fs.readFileSync(`${DIR}/${d.name}/extension.json`, 'utf8'));
  const icons = Object.fromEntries(fs.readdirSync(`${DIR}/${d.name}/icons`).map((f) => [`icons/${f}`, `data:image/svg+xml;base64,${f}`]));
  const runs = m.runs.map((r: object) => ({ controls: [], gutter: [], ...r })).map((r: any) => ({ ...r, gutter: r.gutter.map((g: object) => ({ not: [], ...g })) }));
  return { ...m, runs, icons, skipped: [] } as Extension;
});
beforeAll(() => setExtensions(builtin));

it('清单里用到的图标和文字都有', () => {
  for (const r of builtin.flatMap((e) => e.runs)) {
    for (const c of r.controls ?? []) expect(fs.existsSync(`src/ui/icons/${c.icon}.svg`), c.icon).toBe(true);
    for (const s of sections(r.type)[0].fields) expect(s.label.endsWith(':') || s.label.endsWith('：'), s.label).toBe(true);
    expect(typeIcon(r.type).startsWith('data:')).toBe(true);
    expect(typeTitle(r.type)).not.toBe(r.type);
  }
  expect(sdkKinds().every((k) => kindTitle(k) && kindIcon(k))).toBe(true);
});

it('只在有这种工程的项目里露面', () => {
  expect(runTypes()).not.toContain('flutter');
  useFoundProjects.setState({ project: 'p', projects: [{ kind: 'flutter', dir: '', name: 'shop' }] });
  expect(runTypes().slice(0, 2)).toEqual(['flutter', 'flutterTest']);
});

it('文件：图标、运行按钮', () => {
  expect([matchesName('*_test.dart', 'a_test.dart'), matchesName('*.dart', 'a.dart.txt'), matchesName('a.b', 'axb')]).toEqual([true, false, false]);
  expect([fileIcon('lib/a.dart').startsWith('data:'), fileIcon('a.java')]).toEqual([true, 'ft_java']);
  expect(['lib/a.dart', 'test/a_test.dart', 'a.txt'].map(maybeRunnable)).toEqual([true, true, false]);
});

it('表单：缺省的不写进配置，别的字段去掉；不认识的类型一个字也不动', () => {
  const c = { id: 'x', name: ' shop ', type: 'flutter', cwd: 'apps/shop', target: 'apps/shop/lib/dev.dart', mode: '', device: ' ', goals: ['x'], toolArgs: [] } as RunConfig;
  expect(clean(c)).toEqual({ id: 'x', name: 'shop', type: 'flutter', cwd: 'apps/shop', target: 'apps/shop/lib/dev.dart' });
  expect([summary(c), summary({ ...c, target: undefined }), summary({ name: 't', type: 'flutterTest', path: 'test/a_test.dart', test: 'adds$' } as any)]).toEqual(['lib/dev.dart', 'lib/main.dart', 'test/a_test.dart adds$']);
  const other = { id: 'y', name: 'z ', type: 'someone.zig/run', deep: { a: [1] }, mode: '' } as RunConfig;
  expect([isKnown(other.type), clean(other), problem(other)]).toEqual([false, { ...other, name: 'z' }, null]);
});

it('重跑失败的：名字拼成一个正则，没能运行的文件不算', () => {
  const at = { file: { root: '/p', path: 'a' }, line: 1, column: 0 };
  const suites = [{ name: 't', time: 0, cases: [{ name: 'cart adds "two" 100%', class: '', status: 'failed', time: 0, at }, { name: '购物车 空', class: '', status: 'error', time: 0, at }, { name: 'loading t', class: '', status: 'error', time: 0 }, { name: 'ok', class: '', status: 'passed', time: 0, at }] }] as TestSuite[];
  const c = { id: '1', name: 'all', type: 'flutterTest', cwd: 'a' } as RunConfig;
  expect(rerunFailed(c, suites, 'test')).toEqual({ name: 'all', type: 'flutterTest', cwd: 'a', test: 'cart adds .two. 100.$|购物车 空$' });
  expect([rerunFailed(c, suites), rerunFailed(c, [{ ...suites[0], cases: suites[0].cases.slice(2) }], 'test')]).toEqual([null, null]);
});

it('控制台里“位置 空格 行号”的写法', () => {
  const of = (l: string) => findLinks(l).map((x) => (x.kind === 'file' ? [x.file, x.line, l.slice(x.from, x.to)] : x));
  expect(of('test\\cart_test.dart 10:7                            main.<fn>.<fn>')).toEqual([['test\\cart_test.dart', 9, 'test\\cart_test.dart 10:7']]);
  expect(of('  package:shop/src/cart.dart 3:5  Cart.add')).toEqual([['lib/src/cart.dart', 2, 'src/cart.dart 3:5']]);
  expect(of('took 1.5 s at 10:30 today')).toEqual([]);
});
