/** 编辑区里的堆栈标签：粘贴来的异常，或 JVM 线程转储。文件名都可以点。 */
import { useCallback, useMemo, useState } from 'react';
import { tr } from '@/i18n';
import { openEditor } from '@/state/layout';
import { Banner, SearchField, Splitter, prompt } from '@/ui';
import { CodeEditor } from '@/ui/editor';
import { Tree } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import { linksOnly } from './console';
import { groupThreads, isThreadDump, parseDump, tidyStack } from './threads';
import type { Thread, ThreadState } from './threads';
import './run.css';

const STATE: Record<ThreadState, () => string> = {
  RUNNABLE: () => tr('running', '运行中'), BLOCKED: () => tr('blocked', '被锁挡住'), WAITING: () => tr('waiting', '等待'), TIMED_WAITING: () => tr('sleeping', '限时等待'),
  NEW: () => tr('new', '未启动'), TERMINATED: () => tr('terminated', '已结束'), '': () => '',
};
const ICON: Record<ThreadState, string> = { RUNNABLE: 'stateReady', BLOCKED: 'stateFailed', WAITING: 'stateIdle', TIMED_WAITING: 'stateIdle', NEW: 'stateIdle', TERMINATED: 'stateIdle', '': 'stateIdle' };

export const StackText = ({ value, label }: { value: string; label: string }) => {
  const extension = useMemo(linksOnly, []);
  return <CodeEditor value={value} readOnly lineNumbers={false} caretRow={false} extensions={extension} ariaLabel={label} />;
};

interface Node extends TreeNodeLike<Node> {
  threads: Thread[];
}

function Threads({ text }: { text: string }) {
  const dump = useMemo(() => parseDump(text), [text]);
  const [query, setQuery] = useState('');
  const [picked, setPicked] = useState<string | null>(null);
  const q = query.trim().toLowerCase();
  const roots = useMemo(
    () =>
      groupThreads(dump.threads.filter((t) => !q || t.text.toLowerCase().includes(q))).map((g, i): Node => ({
        id: `g${i}`, threads: g, children: g.length > 1 ? g.map((t, k) => ({ id: `g${i}/${k}`, threads: [t] })) : undefined,
      })),
    [dump, q],
  );
  const view = useCallback(({ threads: [t], threads }: Node): NodeView => {
    const top = /\bat (?:[\w.$@-]+\/{1,2})*([\w.$]+\.[\w$<>]+)\(/.exec(t.stack)?.[1]?.split('.').slice(-2).join('.');
    return { icon: ICON[t.state], text: [{ text: threads.length > 1 ? tr(`${threads.length} threads: ${t.name}…`, `${threads.length} 个线程：${t.name}…`) : t.name, main: true }, { text: `  ${[STATE[t.state](), top].filter(Boolean).join('  ')}`, gray: true }] };
  }, []);
  const all = useMemo(() => roots.flatMap((r) => [r, ...(r.children ?? [])]), [roots]);
  const shown = all.find((n) => n.id === picked) ?? roots.find((n) => n.threads[0].state === 'BLOCKED') ?? roots[0];
  // 谁拿着它在等的那把锁。
  const owner = shown?.threads[0].waiting && dump.threads.find((t) => t.holds.includes(shown.threads[0].waiting!) && t !== shown.threads[0]);
  return (
    <div className="stack-tab">
      {dump.deadlock && <Banner type="error">{tr('The program has a deadlock. See the end of the text for the threads involved.', '程序发生了死锁，涉及的线程见文字末尾。')}</Banner>}
      <Splitter
        direction="horizontal" storageKey="run.threads" defaultSize={0.42} minFirst={180} minSecond={200} divider="line"
        first={
          <div className="stack-list">
            <SearchField value={query} onChange={setQuery} width="100%" placeholder={tr(`Filter ${dump.threads.length} threads`, `在 ${dump.threads.length} 个线程中筛选`)} />
            <Tree<Node> roots={roots} view={view} defaultExpanded={false} multi={false} searchText={false} ariaLabel={tr('Threads', '线程')} onSelectionChange={([n]) => n && setPicked(n.id)} empty={tr('Nothing found', '没有找到')} />
          </div>
        }
        second={
          <div className="stack-tab">
            {owner && <Banner type="info">{tr(`Waiting for a lock held by “${owner.name}”`, `在等“${owner.name}”持有的锁`)}</Banner>}
            <div className="stack-text">{shown && <StackText label={tr('Stack', '堆栈')} value={shown.threads.map((t) => t.text).join('\n\n') + (dump.deadlock ? `\n\n${dump.deadlock}` : '')} />}</div>
          </div>
        }
      />
    </div>
  );
}

function StackTab({ text }: { text: string }) {
  return isThreadDump(text) ? <Threads text={text} /> : <div className="stack-text"><StackText value={text} label={tr('Stack trace', '堆栈')} /></div>;
}

let seq = 0;
export function openStack(text: string, title: string) {
  openEditor({ id: `stack:${++seq}`, title, icon: 'stackFold', component: StackTab, props: { text } });
}

export async function analyzeStack() {
  const text = await prompt({
    title: tr('Analyze Stack Trace', '分析堆栈'), okText: tr('Analyze', '分析'), multiline: true, mono: true, width: 720,
    message: tr('Paste a stack trace or a thread dump. File names become links to the project source.', '粘贴异常堆栈或线程转储，里面的文件名可以点击跳到项目源码。'),
  });
  if (text) openStack(isThreadDump(text) ? text : tidyStack(text), isThreadDump(text) ? tr('Thread Dump', '线程转储') : tr('Stack Trace', '堆栈'));
}
