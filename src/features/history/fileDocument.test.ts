import { beforeEach, expect, it, vi } from 'vitest';

const rpc = vi.hoisted(() => vi.fn());
vi.mock('@/api/client', () => ({ rpc, on: () => () => {}, isTauri: false, toRpcError: (e: any) => ({ code: e.code ?? 'error', message: e.message }) }));
const confirm = vi.hoisted(() => vi.fn());
vi.mock('@/ui', () => ({ confirm }));
const [notify, removeNotification] = vi.hoisted(() => [vi.fn(), vi.fn()]);
vi.mock('@/state/notifications', () => ({ notify, notifyError: vi.fn(), removeNotification }));
const { closeDocument, keepDocument, openDocument, ownDocument, saveAllDocuments, saveLeaving, settleDocument, touches } = await import('./fileDocument');

const file = { root: '/r', path: 'f' };
let disk = '';
let during: (() => void) | null = null;
let fail = false;
beforeEach(() => {
  disk = 'one';
  during = null;
  fail = false;
  confirm.mockReset();
  rpc.mockReset().mockImplementation(async (cmd: string, a: any) => {
    if (cmd === 'content.load') return { exists: true, text: disk, hash: `h:${disk}`, encoding: 'UTF-8', bom: false, eol: 'lf' };
    const cb = during;
    during = null;
    cb?.();
    if (fail) throw new Error('disk full');
    disk = a.text;
    return { hash: `h:${disk}` };
  });
});
const open = async () => {
  const d = openDocument(file);
  await vi.waitFor(() => expect(d.state.disk).not.toBeNull());
  return d;
};

it('变化的路径里有没有这个文件：自己、所在目录、大小写不同；不知道时当作有', () => {
  expect(touches(null, 'src/A.java')).toBe(true);
  expect(touches(undefined, 'src/A.java')).toBe(true);
  expect(touches(['src/B.java', 'src/A.java.bak', 'sr'], 'src/A.java')).toBe(false);
  expect(touches(['x', 'src/a.java'], 'src/A.java')).toBe(true);
  expect(touches(['src'], 'src/A.java')).toBe(true);
  expect(touches(['src/'], 'src/A.java')).toBe(true);
  expect(touches(['caf\u0065\u0301.txt'], 'caf\u00e9.txt')).toBe(true);
  expect(touches([], 'src/A.java')).toBe(false);
});

it('关闭标签时，保存期间继续输入的内容也写入磁盘', async () => {
  const d = await open();
  d.edit('two');
  during = () => d.edit('two three');
  expect(await closeDocument(file)).toBe(true);
  expect(disk).toBe('two three');
  expect(confirm).not.toHaveBeenCalled();
});

it('保存失败时询问：取消则留下编辑，确认才放弃', async () => {
  const d = await open();
  d.edit('two');
  fail = true;
  confirm.mockResolvedValueOnce(false);
  expect(await closeDocument(file)).toBe(false);
  expect(openDocument(file)).toBe(d);
  expect(d.state.text).toBe('two');
  confirm.mockResolvedValueOnce('ok');
  expect(await closeDocument(file)).toBe(true);
  expect(confirm).toHaveBeenCalledTimes(2);
  expect(disk).toBe('one');
});

it('先问后关：同意放弃的不再问第二遍，决定留下后要重新问', async () => {
  const d = await open();
  d.edit('two');
  fail = true;
  confirm.mockResolvedValue('ok');
  expect(await settleDocument(file)).toBe(true);
  expect(openDocument(file)).toBe(d);
  keepDocument(file);
  expect(await settleDocument(file)).toBe(true);
  expect(confirm).toHaveBeenCalledTimes(2);
  expect(await closeDocument(file)).toBe(true);
  expect(confirm).toHaveBeenCalledTimes(2);
});

it('两个项目标签开着同一个文件：关掉一个，另一个里接着改的照样存', async () => {
  const d = await open();
  ownDocument(file, 'whole');
  ownDocument(file, 'part');
  ownDocument(file, 'part');
  d.edit('two');
  expect(await closeDocument(file, 'part')).toBe(true);
  expect(disk).toBe('two');
  expect(openDocument(file)).toBe(d);
  d.edit('three');
  expect(await closeDocument(file, 'whole')).toBe(true);
  expect(disk).toBe('three');
  expect(openDocument(file)).not.toBe(d);
  await closeDocument(file);
});

/** 由别的程序提供页面时才会有：连不上服务器。 */
const offline = () => Object.assign(new Error('no answer'), { code: 'transport' });

it('连不上服务器时过一会儿再存，只提示一次，存成后撤掉提示', async () => {
  const d = await open();
  vi.useFakeTimers();
  try {
    notify.mockReset();
    const save = rpc.getMockImplementation()!;
    let down = true;
    rpc.mockImplementation(async (cmd: string, a: any) => {
      if (down && cmd === 'content.save') throw offline();
      return save(cmd, a);
    });
    d.edit('two');
    await vi.advanceTimersByTimeAsync(50_000);
    expect(disk).toBe('one');
    expect(notify).toHaveBeenCalledTimes(1);
    down = false;
    await vi.advanceTimersByTimeAsync(15_000);
    expect(disk).toBe('two');
    expect(removeNotification).toHaveBeenCalled();
    expect(await closeDocument(file)).toBe(true);
  } finally {
    vi.useRealTimers();
  }
});

it('连不上时放弃的编辑，恢复以后不会又写回去；留下的会接着存', async () => {
  const d = await open();
  vi.useFakeTimers();
  try {
    const save = rpc.getMockImplementation()!;
    let down = true;
    let hang: ((e: Error) => void) | null = null;
    let slow = false;
    rpc.mockImplementation((cmd: string, a: any) => {
      if (cmd !== 'content.save' || !down) return save(cmd, a);
      return slow ? new Promise((_, no) => (hang = no)) : Promise.reject(offline());
    });
    d.edit('two');
    // 正在问的时候连接恢复了：用户还没有回答，不能先替他存下去。
    confirm.mockImplementationOnce(async () => {
      down = false;
      await vi.advanceTimersByTimeAsync(40_000);
      down = true;
      return false;
    });
    expect(await settleDocument(file)).toBe(false);
    expect(disk).toBe('one');
    // 选了留下：接着自动存。
    keepDocument(file);
    down = false;
    await vi.advanceTimersByTimeAsync(16_000);
    expect(disk).toBe('two');

    // 选了放弃，但窗口还没有真正关掉：别处要求全部保存时也不算它。
    down = true;
    d.edit('three');
    confirm.mockResolvedValueOnce('ok');
    expect(await settleDocument(file)).toBe(true);
    down = false;
    await saveAllDocuments();
    await vi.advanceTimersByTimeAsync(40_000);
    expect(disk).toBe('two');

    // 补存卡在半路时关掉标签：它失败之后不能再给自己排下一次。
    down = true;
    slow = true;
    d.edit('four');
    const stuck = d.save();
    await vi.advanceTimersByTimeAsync(0);
    d.dispose();
    hang!(offline());
    await stuck;
    down = false;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(disk).toBe('two');
    slow = false;
    d.abandoned = 'four';
    expect(await closeDocument(file)).toBe(true);
  } finally {
    vi.useRealTimers();
  }
});

it('页面消失时正好在保存：不等那一次，直接把最新内容交出去；放弃的不交', async () => {
  const d = await open();
  const save = rpc.getMockImplementation()!;
  const sent: string[] = [];
  rpc.mockImplementation((cmd: string, a: any) => (cmd === 'content.save' ? (sent.push(a.text), new Promise(() => {})) : save(cmd, a)));
  saveLeaving();
  expect(sent).toEqual([]);
  d.edit('two');
  void d.save();
  d.edit('two three');
  saveLeaving();
  expect(sent).toEqual(['two', 'two three']);
  d.abandoned = 'two three';
  saveLeaving();
  expect(sent).toHaveLength(2);
  d.dispose();
});
