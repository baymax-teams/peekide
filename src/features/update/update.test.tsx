// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeEach, expect, it, vi } from 'vitest';
import { setLanguage } from '@/i18n';
import { useDialogs } from '@/state/dialogs';
import { useNotifications } from '@/state/notifications';
import { useSettingsStore } from '@/state/settings';
import { DialogHost } from '@/ui';
import { checkNow, checkQuietly, initUpdates, notesFor, setUpdateBackend, useUpdate } from './store';
import type { UpdateStatus } from './store';

(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('@/state/settings', async (orig) => {
  const m = await orig<typeof import('@/state/settings')>();
  return { ...m, setUiState: (k: string, v: unknown) => m.useSettingsStore.setState((s: any) => ({ settings: { ...s.settings, ui: { ...s.settings.ui, [k]: v } } })) };
});

const release = { version: '9.0.0', notes: '## New\n\nEnglish\n\n---\n\n## 新功能\n\n中文', date: null };
let push: (s: UpdateStatus) => void = () => {};
let calls: string[] = [];
let answer: UpdateStatus = { phase: 'upToDate' };
const flush = () => act(async () => { for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r)); });
/** 对话框按需加载，慢的机器上要多等一会儿。 */
const until = async (ok: () => boolean) => { for (let i = 0; i < 400 && !ok(); i++) await act(() => new Promise<void>((r) => setTimeout(r, 25))); };
const press = (text: string) => act(async () => { [...document.querySelectorAll('button')].find((b) => b.textContent === text)!.click(); });
const items = () => useNotifications.getState().items.filter((i) => i.key === 'app.update');

beforeEach(() => {
  setLanguage('zh');
  calls = [];
  answer = { phase: 'upToDate' };
  useSettingsStore.setState({ settings: { ui: {}, appearance: { language: 'zh' } } } as any);
  useDialogs.setState({ stack: [] });
  useNotifications.setState({ items: [] });
  useUpdate.setState({ status: { phase: 'idle' } });
  setUpdateBackend({
    available: true,
    subscribe: (cb) => void (push = cb),
    call: async (cmd) => {
      calls.push(cmd);
      if (cmd === 'update_check') push(answer);
      return (cmd === 'update_check' ? answer : cmd === 'update_status' ? { phase: 'idle' } : null) as any;
    },
  });
  initUpdates();
});

it('更新说明按界面语言取一段；只有一段时都用它', () => {
  expect(notesFor(release.notes, 'zh')).toBe('## 新功能\n\n中文');
  expect(notesFor(release.notes.replace(/\n/g, '\r\n'), 'en')).toBe('## New\n\nEnglish');
  expect(notesFor('only', 'zh')).toBe('only');
});

it('自动检查：没有新版本不打扰，有则提示一次，跳过后不再提示', async () => {
  await checkQuietly();
  expect(items()).toEqual([]);
  answer = { phase: 'available', release };
  await checkQuietly();
  expect(items()).toHaveLength(1);
  items()[0].actions!.find((a) => a.text === '跳过此版本')!.run();
  expect(items()).toEqual([]);
  await checkQuietly();
  expect(items()).toEqual([]);
  useSettingsStore.setState((s: any) => ({ settings: { ...s.settings, ui: { 'update.autoCheck': false } } }));
  calls = [];
  await checkQuietly();
  expect(calls).toEqual([]);
});

it('自动检查失败时安静', async () => {
  answer = { phase: 'failed', message: 'offline', release: null };
  await checkQuietly();
  expect(useNotifications.getState().items).toEqual([]);
});

it('手动检查 → 下载 → 停止或完成 → 重启安装', async () => {
  const root = createRoot(document.body.appendChild(document.createElement('div')));
  await act(async () => root.render(createElement(DialogHost)));
  answer = { phase: 'available', release };
  await act(async () => void checkNow());
  const text = () => document.body.textContent!;
  await until(() => text().includes('9.0.0'));
  expect(text()).toContain('9.0.0');
  expect(text()).toContain('中文');
  expect(text()).not.toContain('English');
  await press('下载');
  expect(calls).toContain('update_download');
  await act(async () => push({ phase: 'downloading', release, received: 1048576, total: 4194304 }));
  expect(text()).toContain('1.0 / 4.0 MB');
  expect(document.querySelector('[role=progressbar]')!.getAttribute('aria-valuenow')).toBe('25');
  await act(async () => push({ phase: 'downloading', release, received: 1048576, total: 4194304, waiting: true }));
  expect(text()).toContain('正在重试');
  await act(async () => push({ phase: 'failed', message: 'reset', release, kept: true }));
  expect(text()).toContain('重试时接着下载');
  calls = [];
  await press('重试');
  expect(calls).toEqual(['update_download']);
  await act(async () => push({ phase: 'downloading', release, received: 1048576, total: 4194304 }));
  await press('停止');
  expect(calls).toContain('update_cancel');
  await act(async () => push({ phase: 'ready', release }));
  await press('重启并更新');
  expect(calls).toContain('update_install');
  await flush();
  expect(useDialogs.getState().stack).toEqual([]);
  root.unmount();
});

it('下载转到后台后，完成时提醒', async () => {
  push({ phase: 'downloading', release, received: 1, total: 2 });
  push({ phase: 'ready', release });
  expect(items()).toHaveLength(1);
  items()[0].actions![0].run();
  await flush();
  expect(calls).toContain('update_install');
});
