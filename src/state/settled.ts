/**
 * 事件一阵一阵来时用：安静 wait 毫秒之后做一次；一直不停（正在编译、AI 正在改文件）时，最迟隔 max 毫秒也做一次。
 * 只写“每来一个就重新计时”的话，忙的时候会一次都轮不到。
 * run 返回 Promise 时，上一次没做完不开始下一次：重新读取会让上一次的结果作废，读得慢就永远显示不出来。
 */
export function settled(run: () => unknown, wait: number, max = 2000) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let first = 0;
  let busy = false;
  let again = false;
  const fire = () => {
    first = 0;
    if (busy) return void (again = true);
    const doing = run();
    if (!(doing instanceof Promise)) return;
    busy = true;
    void doing.finally(() => {
      busy = false;
      if (again) later();
      again = false;
    });
  };
  const later = () => {
    const now = Date.now();
    first ||= now;
    clearTimeout(timer);
    timer = setTimeout(fire, Math.min(wait, Math.max(0, first + max - now)));
  };
  const cancel = () => {
    clearTimeout(timer);
    first = 0;
    again = false;
  };
  return Object.assign(later, { cancel });
}
