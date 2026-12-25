import { expect, it } from 'vitest';
import { groupThreads, isThreadDump, parseDump, tidyStack } from './threads';

const DUMP = `2026-01-01 10:00:00
Full thread dump OpenJDK 64-Bit Server VM (17.0.1+12 mixed mode):

"main" #1 prio=5 os_prio=0 cpu=1ms tid=0x1 nid=0x2 waiting for monitor entry  [0x3]
   java.lang.Thread.State: BLOCKED (on object monitor)
\tat demo.A.run(A.java:5)
\t- waiting to lock <0x00a1> (a java.lang.Object)
\t- locked <0x00b2> (a java.lang.Object)

"pool-1" #12 [99] daemon prio=5 tid=0x4 nid=0x5 waiting on condition
   java.lang.Thread.State: TIMED_WAITING (parking)
\tat jdk.internal.misc.Unsafe.park(java.base@17/Native Method)
\t- parking to wait for  <0x00c3> (a java.util.X)

"pool-2" #13 daemon prio=5 tid=0x6 nid=0x7 waiting on condition
   java.lang.Thread.State: TIMED_WAITING (parking)
\tat jdk.internal.misc.Unsafe.park(java.base@17/Native Method)
\t- parking to wait for  <0x00c4> (a java.util.X)

"VM Thread" os_prio=2 cpu=1ms tid=0x8 nid=0x9 runnable

JNI global refs: 15, weak refs: 0


Found one Java-level deadlock:
=============================
"main":
  waiting to lock
`;

it('线程转储', () => {
  expect(isThreadDump(DUMP)).toBe(true);
  const { threads, deadlock } = parseDump(DUMP.replace(/\n/g, '\r\n'));
  expect(threads.map((t) => [t.name, t.state, t.daemon, t.waiting])).toEqual([['main', 'BLOCKED', false, '00a1'.replace('00a1', '0x00a1')], ['pool-1', 'TIMED_WAITING', true, '0x00c3'], ['pool-2', 'TIMED_WAITING', true, '0x00c4'], ['VM Thread', '', false, undefined]]);
  expect(threads[0].holds).toEqual(['0x00b2']);
  expect(threads[3].text).not.toContain('JNI');
  expect(deadlock).toMatch(/^Found one[^]*waiting to lock$/);
  expect(groupThreads(threads).map((g) => g.map((t) => t.name))).toEqual([['pool-1', 'pool-2'], ['main'], ['VM Thread']]);
});

it('整理丢了换行的堆栈', () => {
  expect(isThreadDump('java.lang.X\n\tat a.B.c(B.java:1)')).toBe(false);
  const want = 'java.lang.Error: boom at noon\n\tat a.B.c(B.java:1)\n\tat a.B$1.<init>(B.java:2)\nCaused by: x.Y: z\n\tat q.W.e(Native Method)\n... 3 more';
  expect(tidyStack('java.lang.Error: boom at noon at a.B.c(B.java:1) at a.B$1.<init>(B.java:2) Caused by: x.Y: z at q.W.e(Native Method) ... 3 more')).toBe(want);
  expect(tidyStack(want.replace(/\n/g, '\\n').replace(/\t/g, '\\t'))).toBe(want);
  expect(tidyStack(want)).toBe(want);
});
