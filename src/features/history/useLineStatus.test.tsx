import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeEach, expect, it, vi } from 'vitest';
import type { StatusData } from './lineStatusModel';

const rpc = vi.hoisted(() => vi.fn());
vi.mock('@/api/client', async (original) => ({ ...(await original<object>()), rpc, on: () => () => {} }));
const { TabContentContext } = await import('@/app/toolWindowContext');
const { useProject } = await import('@/state/project');
const { useChanges } = await import('@/state/changes');
const { useSettingsStore } = await import('@/state/settings');
const { useLineStatus } = await import('./useLineStatus');
const { FileDocument } = await import('./fileDocument');

(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
const payload = (text: string, x = {}) => ({ exists: true, binary: false, tooLarge: false, text, hash: text, encoding: 'UTF-8', bom: false, eol: 'lf', size: text.length, ...x });
let head: object;
beforeEach(() => {
  useChanges.setState({ snapshot: { version: 1, changelists: [], unversioned: [], unversionedTotal: 0, ignored: [], conflicts: [] } as any });
  useSettingsStore.setState({ settings: { git: { stagingAreaEnabled: true }, changes: {}, ui: {} } as any });
  rpc.mockReset().mockImplementation(async (cmd: string, a: any) => {
    if (cmd === 'content.load') return a.ref.kind === 'revision' ? head : payload(a.ref.kind === 'index' ? 'a\nb' : 'a\nb\nc');
    // 首行已暂存，末行未暂存。
    if (cmd === 'diff.compare') return a.right === 'a\nb' ? [{ left: [0, a.left ? 1 : 0], right: [0, 1] }] : [{ left: [2, 2], right: [2, 3] }];
    if (cmd === 'changes.hunks') return { hunks: [], workHash: '' };
    return null;
  });
});

/** 挂载后返回各标记的归属。 */
async function marks(): Promise<StatusData[]> {
  const doc = new FileDocument({ root: '/r', path: 'f' });
  let status: ReturnType<typeof useLineStatus>;
  const Probe = () => ((status = useLineStatus(doc)), null);
  const root = createRoot(document.createElement('div'));
  await act(async () => root.render(<Probe />));
  await act(() => new Promise((r) => setTimeout(r, 100)));
  const out = status!.ranges.map((r) => r.data as StatusData);
  act(() => root.unmount());
  doc.dispose();
  return out;
}

it.each([
  ['二进制', { binary: true, text: '' }],
  ['过大', { tooLarge: true }],
  ['有损解码', { lossy: true }],
])('HEAD 内容%s时不提供按行取消暂存，未暂存的块照常显示', async (_name, x) => {
  head = payload('x', x);
  const r = await marks();
  expect(r).toHaveLength(1);
  expect(r[0].unstaged).toBeTruthy();
});

it('HEAD 是普通文本时已暂存的块可以取消暂存', async () => {
  head = payload('x');
  expect((await marks()).map((d) => [!!d.staged, !!d.unstaged])).toEqual([[true, false], [false, true]]);
});

it('没改动的文件、没显示的标签不去查改动块；切过去才查', async () => {
  useSettingsStore.setState({ settings: { git: { stagingAreaEnabled: false }, changes: { changelistsEnabled: true, partialChangelistsEnabled: true }, ui: {} } as any });
  useProject.setState({ project: { id: 'p', path: '/r', roots: ['/r'] } as any });
  head = payload('x');
  const asked = () => rpc.mock.calls.filter(([c]) => c === 'changes.hunks').length;
  const snapshot = (paths: string[]) => act(async () => useChanges.setState((s) => ({ snapshot: { ...s.snapshot!, changelists: [{ id: 'l', name: 'l', comment: '', active: true, changes: paths.map((path) => ({ root: '/r', path, status: 'modified' as const })) }] } })));
  const doc = new FileDocument({ root: '/r', path: 'f' });
  const Probe = () => (useLineStatus(doc), null);
  const root = createRoot(document.createElement('div'));
  const show = (active: boolean) => act(async () => root.render(<TabContentContext.Provider value={{ active, headerSlot: null }}><Probe /></TabContentContext.Provider>));
  await show(true);
  await snapshot(['other']);
  expect(asked()).toBe(0);
  await show(false);
  await snapshot(['other', 'f']);
  await snapshot(['f']);
  expect(asked()).toBe(0);
  await show(true);
  expect(asked()).toBe(1);
  await snapshot(['other', 'f']);
  expect(asked()).toBe(2);
  await act(async () => root.unmount());
  doc.dispose();
});
