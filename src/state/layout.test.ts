import { describe, expect, it, vi } from 'vitest';
import { activateEditor, activateToolWindow, canMaximize, closeEditor, closeEditors, openEditor, setToolWindowVisible, toggleMaximized, useLayout } from './layout';
import { useSettingsStore } from './settings';
import { registerToolWindow } from './toolWindows';
import type { Edge } from './toolWindows';

const tab = (id: string, stay = false) => ({ id, title: id, component: () => null, props: {}, mayClose: vi.fn(async () => !stay), beforeClose: vi.fn(async () => true), onStay: vi.fn() });
const open = () => useLayout.getState().editors.map((e) => e.id);

it('一起关闭时，有一个选择留下就一个也不关', async () => {
  const tabs = [tab('a'), tab('b', true), tab('c')];
  useLayout.setState({ editors: tabs, activeEditor: 'a' });
  expect(await closeEditors(['a', 'b', 'c'])).toBe(false);
  expect(open()).toEqual(['a', 'b', 'c']);
  expect(tabs[0].beforeClose).not.toHaveBeenCalled();
  expect(tabs[0].onStay).toHaveBeenCalled();
  expect(tabs[2].mayClose).not.toHaveBeenCalled();
  expect(await closeEditors(['a', 'c'])).toBe(true);
  expect(open()).toEqual(['b']);
});

describe('放大工具窗口', () => {
  const state = () => useLayout.getState();
  /** 开着 files 与 git，编辑区里有 a。 */
  const start = (big: string | null, editors = ['a']) => {
    useSettingsStore.setState({ settings: { ui: {} } as never });
    for (const [id, edge] of Object.entries({ files: 'left', commit: 'left', maven: 'right', git: 'bottom', run: 'bottom' })) registerToolWindow({ id, edge: edge as Edge, title: () => id, icon: '', order: 1 });
    useLayout.setState({ visible: { files: true, git: true }, maximized: null, yielded: null, editors: editors.map((e) => tab(e)), activeEditor: editors[0] ?? null });
    if (big) toggleMaximized(big);
  };

  it('放大底部的：左右两侧照常打开，换成底部的另一个仍是放大的', () => {
    start('git');
    activateToolWindow('files');
    setToolWindowVisible('commit', true);
    setToolWindowVisible('maven', true);
    expect(state().maximized).toBe('git');
    setToolWindowVisible('run', true);
    expect(state().maximized).toBe('run');
    setToolWindowVisible('run', false);
    expect(state().maximized).toBeNull();
  });

  it('放大左边的：打开右边的不影响，打开被挡住的先还原', () => {
    for (const [id, big] of [['maven', 'files'], ['git', null], ['commit', null]] as const) {
      start('files');
      activateToolWindow(id);
      expect(state().maximized, id).toBe(big);
    }
  });

  it('打开文件时让出编辑区，后来打开的都关掉再放大回去', async () => {
    start('git');
    openEditor(tab('diff'));
    openEditor(tab('other'));
    expect(state().maximized).toBeNull();
    await closeEditor('diff');
    expect(state().maximized).toBeNull();
    await closeEditor('other');
    expect(state().maximized).toBe('git');
  });

  it('让出之后用户转去看别的标签、自己改了大小或收起了窗口，就不再放大回去', async () => {
    for (const act of [() => activateEditor('a'), () => (toggleMaximized('git'), toggleMaximized('git')), () => setToolWindowVisible('git', false)]) {
      start('git');
      openEditor(tab('diff'));
      act();
      await closeEditor('diff');
      expect(state().maximized).toBeNull();
    }
  });

  it('没有打开文件时底部的本来就占满，不用放大；两侧的可以', () => {
    start(null, []);
    expect([canMaximize(state(), 'git'), canMaximize(state(), 'files')]).toEqual([false, true]);
    toggleMaximized('git');
    expect(state().maximized).toBeNull();
  });
});
