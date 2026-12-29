import { StrictMode, act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
const rpc = vi.hoisted(() => vi.fn());
vi.mock('@/api/client', () => ({ rpc, on: () => () => {}, toRpcError: (e: unknown) => e }));
vi.mock('@/state/project', () => {
  const s = { project: { id: 'p', name: 'shop' } };
  return { keepStore: () => {}, currentProject: () => s.project, useProject: Object.assign((f: (x: typeof s) => unknown) => f(s), { getState: () => s, subscribe: () => () => {} }) };
});
const { LangPage } = await import('./LangPage');
const { useLang } = await import('./store');

const ts = (found: object | null) => ({ server: 'typescript', program: 'TypeScript', enabled: false, found, lacks: null, plan: 'npm install', state: 'off', progress: null, error: null, memory: null });

it('没查过装没装时不说没有安装，查完再显示', async () => {
  // 平时只查打开了的，关着的 found 为空。
  useLang.setState({ servers: [ts(null)] as any, loaded: true, all: false });
  const answers: ((v: unknown) => void)[] = [];
  rpc.mockImplementation(() => new Promise((r) => answers.push(r)));
  const box = document.createElement('div');
  const root = createRoot(box);
  // 开发模式会挂载两遍，第一遍的回答已经作废。
  await act(async () => root.render(<StrictMode><LangPage /></StrictMode>));
  expect(rpc).toHaveBeenLastCalledWith('lang.status', { project: 'p', all: true });
  expect(answers).toHaveLength(2);
  await act(async () => answers[0]([ts(null)]));
  expect(box.querySelector('input,[role=checkbox]')).toBeNull();
  await act(async () => answers[1]([ts({ version: '7.1.2', path: '/x', source: 'project' })]));
  expect(box.textContent).toMatch(/TypeScript 7\.1\.2/);
  await act(async () => root.unmount());
});
