/** 控制台旁边的测试结果：按类分组，失败的在前，选中即看原因。 */
import { useCallback, useMemo, useState } from 'react';
import type { RunSession, TestCase, TestSuite } from '@/api/contract';
import { tr } from '@/i18n';
import { jump } from '@/features/search/nav';
import { services } from '@/services';
import { declaredRun } from '@/state/extensions';
import { Button, Checkbox, openMenuAt } from '@/ui';
import { Tree } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import { start } from './store';
import { countTests, isBad, methodOf, rerunFailed } from './tests';
import './run.css';

interface Node extends TreeNodeLike<Node> {
  suite: TestSuite;
  test?: TestCase;
}
const ICON = { passed: 'stateReady', failed: 'stateFailed', error: 'stateFailed', skipped: 'stateIdle' } as const;
const secs = (t: number) => (t >= 1 ? tr(`${t.toFixed(2)} s`, `${t.toFixed(2)} 秒`) : tr(`${Math.round(t * 1000)} ms`, `${Math.round(t * 1000)} 毫秒`));

export function TestResults({ session, suites, onPick }: { session: RunSession; suites: TestSuite[]; onPick: (t: TestCase | null) => void }) {
  const n = countTests(suites);
  const [onlyBad, setOnlyBad] = useState(false);
  const roots = useMemo(() => {
    const order = (c: TestCase) => (isBad(c) ? 0 : 1);
    return suites
      .map((suite): Node => ({ id: suite.name, suite, children: suite.cases.filter((c) => !onlyBad || isBad(c)).map((test, i) => ({ id: `${suite.name}#${i}:${test.name}`, suite, test })).sort((a, b) => order(a.test) - order(b.test)) }))
      .filter((s) => s.children!.length)
      .sort((a, b) => Number(!a.suite.cases.some(isBad)) - Number(!b.suite.cases.some(isBad)));
  }, [suites, onlyBad]);
  const open = async ({ suite, test }: Node) => {
    if (test?.at) return jump(test.at.file, test.at.line, test.at.column);
    if (!suite.file) return;
    if (!test) return jump(suite.file);
    // 报告里没有行号：在源文件里找这个方法。
    const { rpc } = await import('@/api/client');
    const { text } = await rpc('content.load', { ref: { kind: 'worktree', ...suite.file } });
    const list = await rpc('search.outline', { path: suite.file.path, text });
    const at = list.find((x) => x.name === methodOf(test.name));
    jump(suite.file, at?.line, at?.column);
  };
  const view = useCallback(({ suite: s, test: t }: Node): NodeView => {
    if (t) return { icon: ICON[t.status], text: [{ text: t.name, main: true }, { text: `  ${t.message?.split('\n')[0] ?? ''}`, gray: true }], right: <span className="secondary">{secs(t.time)}</span> };
    const bad = s.cases.filter(isBad).length;
    return { icon: bad ? 'stateFailed' : 'stateReady', text: [{ text: s.name.split(s.name.includes('/') ? '/' : '.').pop()!, main: true }, { text: bad ? tr(`  ${bad} of ${s.cases.length} failed`, `  ${s.cases.length} 个中 ${bad} 个失败`) : `  ${s.cases.length}`, gray: true }], right: <span className="secondary">{secs(s.time)}</span>, tooltip: s.name };
  }, []);
  const again = rerunFailed(session.config, suites, declaredRun(session.config.type)?.results?.again);
  return (
    <div className="tests">
      <div className="tests-bar">
        <b className={n.bad ? 'dbg-bad' : 'tests-ok'}>{n.bad ? tr(`${n.bad} of ${n.total} failed`, `${n.total} 个中 ${n.bad} 个失败`) : tr(`All ${n.total} passed`, `${n.total} 个全部通过`)}</b>
        {n.skipped > 0 && <span className="secondary">{tr(`${n.skipped} skipped`, `跳过 ${n.skipped} 个`)}</span>}
        <span className="tw-spacer" />
        {n.bad > 0 && <Checkbox checked={onlyBad} onChange={setOnlyBad}>{tr('Failed only', '只看失败')}</Checkbox>}
        {again && <Button onClick={() => void start({ config: { ...again, name: tr(`${session.name} (failed)`, `${session.name}（失败的）`) } })}>{tr('Rerun Failed', '重跑失败的')}</Button>}
      </div>
      <Tree<Node>
        roots={roots} view={view} multi={false} ariaLabel={tr('Test Results', '测试结果')}
        defaultExpanded={(x) => x.suite.cases.some(isBad) || suites.length === 1}
        onSelectionChange={([x]) => onPick(x?.test ?? null)}
        onActivate={(x) => (x.test || !x.children ? (void open(x), true) : false)}
        onContextMenu={({ x, y, node }) => node && openMenuAt({ left: x, right: x, top: y, bottom: y }, [
          { text: tr('Go to Source', '跳到源码'), disabled: !node.suite.file && !node.test?.at, run: () => open(node) },
          { text: tr('Copy Message', '复制失败原因'), icon: 'copy', disabled: !node.test?.detail, run: () => services.copyToClipboard(node.test!.detail!) },
        ])}
      />
    </div>
  );
}
