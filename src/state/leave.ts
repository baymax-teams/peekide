/** 离开当前项目或关闭窗口之前：各功能在这里登记自己的询问与收尾。switch 是换去别的项目，程序和任务都接着跑，不为它们打扰用户。 */
export type LeaveKind = 'switch' | 'project' | 'window';
type Answer = boolean | (() => unknown);
/**
 * 返回 false 阻止离开。要做收不回来的事（停程序）时返回一个函数，全部都同意离开之后才执行：
 * 否则后面某处用户选了留下，前面的已经做掉了。失败由登记方自行处理。
 */
type Guard = (kind: LeaveKind) => Answer | Promise<Answer>;

const guards: Guard[] = [];

/** 返回取消登记的函数。 */
export function beforeLeave(g: Guard): () => void {
  guards.push(g);
  return () => void guards.splice(guards.indexOf(g), 1);
}

/** 后登记的先问：叠在上层的对话框先处理。last 最后问。 */
export async function canLeave(kind: LeaveKind, last: () => boolean | Promise<boolean> = () => true): Promise<boolean> {
  const then: (() => unknown)[] = [];
  for (const g of [...guards].reverse()) {
    const answer = await g(kind);
    if (!answer) return false;
    if (answer !== true) then.push(answer);
  }
  if (!(await last())) return false;
  for (const f of then) await f();
  return true;
}
