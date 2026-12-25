import { expect, it } from 'vitest';
import type { RunConfig, TestSuite } from '@/api/contract';
import { countTests, methodOf, rerunFailed } from './tests';

const suites: TestSuite[] = [
  { name: 'a.A', time: 1, cases: [{ name: 'ok', class: 'a.A', status: 'passed', time: 0 }, { name: 'bad', class: 'a.A', status: 'failed', time: 0 }, { name: 'each(int)[2]', class: 'a.A', status: 'error', time: 0 }] },
  { name: 'a.B', time: 1, cases: [{ name: 'x', class: 'a.B$In', status: 'failed', time: 0 }, { name: 'y', class: 'a.B', status: 'skipped', time: 0 }] },
];

it('统计与重跑失败的测试', () => {
  expect(countTests(suites)).toEqual({ total: 5, bad: 3, skipped: 1 });
  expect(methodOf('adds two')).toBe('adds');
  const mvn = { id: '1', name: 't', type: 'maven', goals: ['-Dtest=a.A', 'test'], modules: ['app'] } as RunConfig;
  expect(rerunFailed(mvn, suites)).toEqual({ name: 't', type: 'maven', modules: ['app'], goals: ['-Dtest=a.A#bad+each,a.B$In#x', '-DfailIfNoTests=false', '-Dsurefire.failIfNoSpecifiedTests=false', 'test'] });
  const gradle = { id: '1', name: 't', type: 'gradle', tasks: [':app:test', '--tests', 'a.*'] } as RunConfig;
  expect(rerunFailed(gradle, suites)!.tasks).toEqual([':app:test', '--tests', 'a.A.bad', '--tests', 'a.A.each', '--tests', 'a.B$In.x']);
  expect(rerunFailed(mvn, [])).toBeNull();
});
