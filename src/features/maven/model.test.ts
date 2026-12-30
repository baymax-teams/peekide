import { expect, it } from 'vitest';
import type { MavenDependency, MavenModule } from '@/api/contract';
import { asXml, configOf, countConflicts, filterTree, rootOf, updateConfig } from './model';

const m = (dir: string, parent?: string): MavenModule => ({ dir, artifactId: dir.split('/').pop() || 'shop', groupId: 'g', version: '1', packaging: 'jar', parent, profiles: [], plugins: [] });
const dep = (artifact: string, o: Partial<MavenDependency> = {}): MavenDependency => ({ group: 'g', artifact, version: '1', type: 'jar', scope: 'compile', children: [], ...o });
const none = { profiles: [], skipTests: false, offline: false, alsoMake: true };

it('在顶层工程里运行，用 -pl 指定模块', () => {
  const list = [m('server'), m('server/api', 'server'), m('server/api/web', 'server/api'), m('tool')];
  expect(rootOf(list, 'server/api/web')).toBe('server');
  expect(configOf(list, list[2], ['package'], { ...none, skipTests: true, profiles: ['dev'] })).toEqual({ type: 'maven', name: 'web [package]', goals: ['package'], cwd: 'server', modules: ['api/web'], alsoMake: true, profiles: ['dev'], skipTests: true });
  expect(configOf(list, list[3], ['clean'], none)).toEqual({ type: 'maven', name: 'tool [clean]', goals: ['clean'], cwd: 'tool' });
  const top = [m(''), m('app', '')];
  expect(configOf(top, top[1], ['test'], { ...none, alsoMake: false })).toEqual({ type: 'maven', name: 'app [test]', goals: ['test'], modules: ['app'] });
  expect(rootOf([m('a', 'b'), m('b', 'a')], 'a')).toBeTypeOf('string');
});

it('更新依赖总是对整个工程，带上 -U', () => {
  const list = [m('server'), m('server/api', 'server')];
  const config = updateConfig(list, list[1], { ...none, profiles: ['dev'] }, '更新依赖');
  expect(config).toEqual({ type: 'maven', name: 'server [更新依赖]', goals: ['test-compile'], cwd: 'server', profiles: ['dev'], updateSnapshots: true });
});

it('依赖树筛选与片段', () => {
  const tree = [dep('spring', { children: [dep('log', { omitted: 'conflict', other: '2' }), dep('core')] }), dep('mysql', { scope: 'runtime' })];
  expect(countConflicts(tree)).toBe(1);
  expect(filterTree(tree, 'LOG', false)).toEqual([dep('spring', { children: [dep('log', { omitted: 'conflict', other: '2' })] })]);
  expect(filterTree(tree, '', true).map((d) => d.artifact)).toEqual(['spring']);
  expect(filterTree(tree, '', false)).toBe(tree);
  expect(asXml(tree[1])).toBe('<dependency>\n    <groupId>g</groupId>\n    <artifactId>mysql</artifactId>\n    <version>1</version>\n    <scope>runtime</scope>\n</dependency>');
});
