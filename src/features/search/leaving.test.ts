// @vitest-environment jsdom
import { expect, it, vi } from 'vitest';

const rpc = vi.hoisted(() => vi.fn());
vi.mock('@/api/client', () => ({ rpc, on: () => () => {}, isTauri: false, toRpcError: (e: unknown) => e }));
const jump = vi.hoisted(() => vi.fn());
vi.mock('./nav', () => ({ jump }));
vi.mock('./QuickOpen', () => ({ symbolItem: vi.fn() }));
vi.mock('./store', () => ({ openSearch: vi.fn(), setQuery: vi.fn(), showUsages: vi.fn() }));
vi.mock('@/features/lang/store', () => ({ served: () => true, placeAt: () => ({ project: 'p', file: { root: '/r', path: 'a.ts' }, text: '', line: 0, column: 0 }) }));
const { EditorView } = await import('@codemirror/view');
const { goToDefinition } = await import('./definition');

const file = { root: '/r', path: 'a.ts' };
const target = { file: { root: '/r', path: 'b.ts' }, line: 3, column: 1, text: '' };
/** 按下跳转键，等结果时做 meanwhile。 */
async function go(meanwhile: () => void) {
  jump.mockReset();
  let answer!: (v: unknown) => void;
  rpc.mockImplementation(() => new Promise((r) => (answer = r)));
  const view = new EditorView({ doc: 'name' });
  let done!: Promise<void>;
  const press = () => (done = goToDefinition(file, view));
  window.addEventListener('keydown', press, { once: true });
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'b', ctrlKey: true }));
  meanwhile();
  answer([target]);
  await done;
  return jump.mock.calls.length;
}

it('等跳转结果时又去做别的，迟到的结果不再跳；只是松开或按着原来的键不算', async () => {
  expect(await go(() => {})).toBe(1);
  expect(await go(() => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'b', ctrlKey: true, repeat: true })))).toBe(1);
  expect(await go(() => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Shift' })))).toBe(1);
  expect(await go(() => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'p', ctrlKey: true })))).toBe(0);
  expect(await go(() => window.dispatchEvent(new MouseEvent('pointerdown')))).toBe(0);
});
