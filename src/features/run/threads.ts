/** 解析 JVM 线程转储与粘贴来的堆栈。纯函数。 */

export type ThreadState = 'RUNNABLE' | 'BLOCKED' | 'WAITING' | 'TIMED_WAITING' | 'NEW' | 'TERMINATED' | '';
export interface Thread {
  name: string;
  state: ThreadState;
  daemon: boolean;
  /** 从名字那一行起的完整内容。 */
  text: string;
  /** 只有调用帧，用来判断是不是停在同一处。 */
  stack: string;
  /** 正在等的锁，以及自己持有的锁。 */
  waiting?: string;
  holds: string[];
}
export interface Dump {
  threads: Thread[];
  /** JVM 自己找出的死锁说明。 */
  deadlock: string | null;
}

const HEAD = /^"(.*)"(?: #\d+)?(?: \[\d+\])?( daemon)?(?: |$)/;

export const isThreadDump = (text: string) => /^Full thread dump/m.test(text) || (text.match(/^".*" .*(?:prio=|tid=|nid=|#\d+)/gm)?.length ?? 0) > 1;

export function parseDump(text: string): Dump {
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  const threads: Thread[] = [];
  let at: string[] | null = null;
  const done = () => {
    if (!at) return;
    const m = HEAD.exec(at[0])!;
    while (at.length && !at[at.length - 1].trim()) at.pop();
    const body = at.join('\n');
    const state = (/java\.lang\.Thread\.State: (\w+)/.exec(body)?.[1] ?? '') as ThreadState;
    threads.push({
      name: m[1], daemon: !!m[2], state, text: body,
      stack: at.filter((l) => /^\s*at /.test(l)).join('\n'),
      waiting: /- (?:waiting to lock|parking to wait for|waiting to re-lock in wait\(\)|waiting on)\s+<(\w+)>/.exec(body)?.[1],
      holds: [...body.matchAll(/- locked <(\w+)>/g)].map((x) => x[1]),
    });
    at = null;
  };
  let end = lines.findIndex((l) => /^Found (?:one|\d+) Java-level deadlock/.test(l));
  if (end < 0) end = lines.length;
  for (const l of lines.slice(0, end)) {
    if (HEAD.test(l)) {
      done();
      at = [l];
    } else if (at) {
      if (/^(JNI global ref|Heap$|Full thread dump)/.test(l)) done();
      else at.push(l);
    }
  }
  done();
  return { threads, deadlock: end < lines.length ? lines.slice(end).join('\n').trim() : null };
}

/** 停在同一处的线程合在一起，数量多的在前；没有堆栈的归为一组放最后。 */
export function groupThreads(threads: readonly Thread[]): Thread[][] {
  const by = new Map<string, Thread[]>();
  for (const t of threads) by.set(`${t.state}\n${t.stack}`, [...(by.get(`${t.state}\n${t.stack}`) ?? []), t]);
  return [...by.values()].sort((a, b) => Number(!a[0].stack) - Number(!b[0].stack) || b.length - a.length);
}

/** 从日志系统、聊天里复制来的堆栈常常丢了换行或带着转义，整理成一行一帧。 */
export function tidyStack(text: string): string {
  let s = text.replace(/\r\n?/g, '\n');
  if (!s.includes('\n') || /\\n(?:\\t|\s)*at /.test(s)) s = s.replace(/(?:\\r)?\\n/g, '\n').replace(/\\t/g, '\t');
  return s
    .replace(/[ \t]+(?=at [\w.$<>/@-]+\([^)\n]*\))/g, '\n\t')
    .replace(/\n\n\t/g, '\n\t')
    .replace(/([^\n])[ \t]+(Caused by: |Suppressed: |\.\.\. \d+ (?:more|common frames omitted))/g, '$1\n$2')
    .replace(/^[ \t]*at /gm, '\tat ')
    .trim();
}
