import { expect, it } from 'vitest';
import type { RunConfig } from '@/api/contract';
import { clean, problem, sections } from './fields';
import { RUN_TYPES } from './text';

it('保存时去掉缺省值与别的类型的字段', () => {
  const c: RunConfig = { id: 'x', name: ' a ', type: 'java', folder: '', mainClass: ' a.B ', build: true, utf8: false, script: 'dev', args: [], env: {}, port: 80, openUrl: false, inheritEnv: true };
  expect(clean(c)).toEqual({ id: 'x', name: 'a', type: 'java', mainClass: 'a.B', utf8: false, port: 80 });
  expect(clean({ id: '', name: 'c', type: 'compound', configurations: ['a'], port: 1 })).toEqual({ id: '', name: 'c', type: 'compound', configurations: ['a'] });
});

it('必填项', () => {
  const of = (c: Partial<RunConfig>) => problem({ id: '', name: 'n', type: 'shell', ...c } as RunConfig);
  expect(of({ command: 'x' })).toBeNull();
  expect(of({ name: ' ', command: 'x' })).not.toBeNull();
  for (const t of ['java', 'jar', 'maven', 'gradle', 'npm', 'node', 'python', 'shell', 'compound'] as const) expect(of({ type: t }), t).not.toBeNull();
  expect(of({ type: 'npm', command: 'install' })).toBeNull();
  expect(of({ type: 'python', module: 'a' })).toBeNull();
});

it('每种类型的字段名不重复', () => {
  for (const t of RUN_TYPES) {
    const keys = sections(t).flatMap((s) => s.fields.map((f) => f.key));
    expect(new Set(keys).size, t).toBe(keys.length);
  }
});
