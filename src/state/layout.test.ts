import { expect, it, vi } from 'vitest';
import { closeEditors, useLayout } from './layout';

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
