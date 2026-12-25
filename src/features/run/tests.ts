/** 测试结果的整理与重跑。纯函数。 */
import type { RunConfig, TestCase, TestSuite } from '@/api/contract';

export const isBad = (c: TestCase) => c.status === 'failed' || c.status === 'error';

export function countTests(suites: readonly TestSuite[]) {
  const all = suites.flatMap((s) => s.cases);
  return { total: all.length, bad: all.filter(isBad).length, skipped: all.filter((c) => c.status === 'skipped').length };
}

/** 参数化测试的名字带着参数：`each(int)[1]`、`each[1]`，按方法名重跑。 */
export const methodOf = (name: string) => /^[\w$]+/.exec(name)?.[0] ?? name;

/** 只重跑失败的；没有失败的返回 null。 */
export function rerunFailed(c: RunConfig, suites: readonly TestSuite[]): Omit<RunConfig, 'id'> | null {
  const by = new Map<string, Set<string>>();
  for (const s of suites) for (const t of s.cases.filter(isBad)) by.set(t.class || s.name, (by.get(t.class || s.name) ?? new Set()).add(methodOf(t.name)));
  if (!by.size) return null;
  const { id: _id, ...rest } = c;
  if (c.type === 'gradle') {
    const tasks: string[] = [];
    const old = (c.tasks ?? []) as string[];
    for (let i = 0; i < old.length; i++) {
      if (old[i] === '--tests') i++;
      else tasks.push(old[i]);
    }
    return { ...rest, tasks: [...tasks, ...[...by].flatMap(([k, m]) => [...m].flatMap((x) => ['--tests', `${k}.${x}`]))] };
  }
  const goals = ((c.goals ?? []) as string[]).filter((g) => !g.startsWith('-Dtest='));
  const flags = ['-DfailIfNoTests=false', '-Dsurefire.failIfNoSpecifiedTests=false'].filter((f) => !goals.includes(f));
  return { ...rest, goals: [`-Dtest=${[...by].map(([k, m]) => `${k}#${[...m].join('+')}`).join(',')}`, ...flags, ...goals] };
}
