import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { afterEach, expect, it } from 'vitest';
import { pressed } from './listKeys';
import { setShortcutOverrides, shortcutText } from './registry';

const key = (code: string, name: string, mods: Partial<KeyboardEvent> = {}) => ({ code, key: name, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...mods }) as KeyboardEvent;
afterEach(() => setShortcutOverrides({}));

it('改了键，判断与提示都用新的', () => {
  const [f2, f8] = [key('F2', 'F2'), key('F8', 'F8')];
  expect([pressed(f2, 'list.edit'), pressed(f8, 'list.edit')]).toEqual([true, false]);
  setShortcutOverrides({ 'list.edit': ['F8'] });
  expect([pressed(f2, 'list.edit'), pressed(f8, 'list.edit'), shortcutText('list.edit')]).toEqual([false, true, 'F8']);
});

it('带了别的修饰键就不算；小键盘上的删除键也认', () => {
  // Ctrl+F4 关标签、Alt+F4 关窗口，不能当成打开。
  expect(pressed(key('F4', 'F4', { ctrlKey: true, metaKey: true }), 'list.open')).toBe(false);
  expect(pressed(key('F4', 'F4', { altKey: true }), 'list.open')).toBe(false);
  expect(pressed(key('NumpadDecimal', 'Delete'), 'list.delete')).toBe(true);
  expect(pressed(key('NumpadDecimal', '.'), 'list.delete')).toBe(false);
});

it('列表和树里不再写死这些键', () => {
  const files = readdirSync('src', { recursive: true, encoding: 'utf8' }).filter((f) => /\.tsx?$/.test(f) && !f.includes('.test.'));
  const fixed = files.flatMap((f) => readFileSync(join('src', f), 'utf8').split('\n').filter((l) => /\.key [!=]== '(F\d+|Delete|Insert)'|shortcut: (isMac|'F\d)/.test(l)).map((l) => `${f.replaceAll('\\', '/')}: ${l.trim()}`));
  // 清空一个筛选条件、终端粘贴、隐藏输入提示：不是对列表里的东西做什么。
  expect(fixed.filter((l) => !/^(features\/log\/FilterBar\.tsx|features\/terminal\/pane\.ts|ui\/editor\/visuals\.ts):/.test(l))).toEqual([]);
});
