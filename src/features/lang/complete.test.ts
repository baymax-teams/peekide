import { CompletionContext } from '@codemirror/autocomplete';
import { EditorState } from '@codemirror/state';
import { beforeEach, expect, it, vi } from 'vitest';

const rpc = vi.hoisted(() => vi.fn());
vi.mock('@/api/client', () => ({ rpc, on: () => () => {}, toRpcError: (e: unknown) => e }));
vi.mock('@/state/project', () => ({ keepStore: () => {}, currentProject: () => ({ id: 'p' }), useProject: Object.assign(() => null, { getState: () => ({ project: { id: 'p' } }), subscribe: () => () => {} }) }));
vi.mock('./markup', () => ({ markupDom: () => ({ dom: null, destroy: () => {} }) }));
const { extraChanges, semanticSource } = await import('./complete');
const { useLang } = await import('./store');

const ask = (text: string, path = 'a.ts', explicit = false) => {
  const pos = text.indexOf('|');
  const state = EditorState.create({ doc: text.replace('|', '') });
  return semanticSource({ root: '/r', path })(new CompletionContext(state, pos, explicit));
};
const item = (label: string, o = {}) => ({ id: 0, label, kind: 'method', detail: 'd', filter: label, text: label, deprecated: false, ...o });
beforeEach(() => {
  rpc.mockReset();
  useLang.setState({ servers: [], loaded: true });
});

it('没有服务器时，只在点号后面问内置的推断', async () => {
  rpc.mockResolvedValue([{ name: 'total', kind: 'method', detail: 'int total()', owner: 'Order' }]);
  const r = await ask('order.to|');
  expect(rpc).toHaveBeenCalledWith('search.complete', expect.objectContaining({ line: 0, column: 8, text: 'order.to' }));
  expect([r!.from, r!.options[0].label, r!.options[0].type]).toEqual([6, 'total', 'method']);
  rpc.mockClear();
  // 名字中间、数字、单个冒号都不问。
  expect([await ask('tot|'), await ask('1.|'), await ask('a: x|'), await ask('x = |')]).toEqual([null, null, null, null]);
  expect(rpc).not.toHaveBeenCalled();
  await ask('Shop::ne|', 'a.rs');
  expect(rpc).toHaveBeenCalledTimes(1);
  expect(await ask('a.b|', 'a.css')).toBeNull();
});

it('有服务器就用它的；它没答上来再退回内置的', async () => {
  useLang.setState({ servers: [{ server: 'typescript', enabled: true } as any] });
  rpc.mockImplementation(async (cmd: string) => (cmd === 'lang.complete' ? { items: [item('beta'), item('alpha', { deprecated: true })], incomplete: true } : []));
  const r = await ask('x.|');
  expect(rpc).toHaveBeenCalledWith('lang.complete', expect.objectContaining({ typed: '', trigger: '.' }));
  // 保持服务器排的次序；列表不全时每次重问。
  expect([r!.options.map((o) => o.label), r!.options[0].boost! > r!.options[1].boost!, r!.options[1].type, r!.validFor]).toEqual([['beta', 'alpha'], true, 'method deprecated', undefined]);
  await ask('al|');
  expect(rpc).toHaveBeenLastCalledWith('lang.complete', expect.objectContaining({ typed: 'al', trigger: undefined }));
  rpc.mockImplementation(async (cmd: string) => (cmd === 'lang.complete' ? null : [{ name: 'm', kind: 'field', detail: '', owner: '' }]));
  expect((await ask('x.|'))!.options[0].label).toBe('m');
});

it('自动导入加在别的行；正在输入的那一行不动', () => {
  const s = EditorState.create({ doc: "import a;\n\nfoo.ba\n" });
  const at = (l: number, c: number): [number, number] => [l, c];
  expect(extraChanges(s, [{ from: at(1, 0), to: at(1, 0), text: 'import b;\n' }, { from: at(2, 0), to: at(2, 3), text: 'x' }, { from: at(99, 0), to: at(99, 0), text: 'y' }], 2)).toEqual([{ from: 10, to: 10, insert: 'import b;\n' }]);
});
