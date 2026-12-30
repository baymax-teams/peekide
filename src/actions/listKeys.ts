/**
 * 各个列表、树里意思相同的键：在快捷键设置里改一处，处处跟着变，菜单上的提示也一样。
 * 做什么由各处自己决定，所以这里登记的动作本身不能执行，用 `pressed` 判断。
 */
import type { KeyboardEvent as ReactKeyboardEvent } from 'react';
import { tr } from '@/i18n';
import { eventShortcut, getAction, normalizeShortcut, registerActions, shortcutsOf, type Shortcut } from './registry';

const KEYS = {
  'list.open': { text: () => tr('Open or Edit Source', '打开或编辑源文件'), shortcut: { mac: ['F4', 'Mod+Down'], win: 'F4' } },
  'list.edit': { text: () => tr('Rename or Edit', '重命名或修改'), shortcut: { mac: ['F2', 'Shift+F6'], win: ['F2', 'Shift+F6'] } },
  'list.delete': { text: () => tr('Delete or Remove', '删除或移除'), shortcut: { mac: ['Backspace', 'Delete'], win: 'Delete' } },
  'list.add': { text: () => tr('Add', '添加'), shortcut: { mac: 'Insert', win: 'Insert' } },
  'files.new': { text: () => tr('New File', '新建文件'), shortcut: { mac: 'Mod+N', win: 'Alt+Insert' }, context: 'filesTree' },
  'files.cut': { text: () => tr('Cut', '剪切'), shortcut: { mac: 'Mod+X', win: 'Mod+X' }, context: 'filesTree' },
  'files.copy': { text: () => tr('Copy', '复制'), shortcut: { mac: 'Mod+C', win: 'Mod+C' }, context: 'filesTree' },
  'files.paste': { text: () => tr('Paste', '粘贴'), shortcut: { mac: 'Mod+V', win: 'Mod+V' }, context: 'filesTree' },
  'push.editAll': { text: () => tr('Edit All Targets', '编辑全部目标'), shortcut: { mac: 'Alt+F2', win: 'Alt+F2' }, context: 'push' },
} satisfies Record<string, { text: () => string; shortcut: Shortcut; context?: string }>;
export type ListKey = keyof typeof KEYS;

registerActions(...Object.entries(KEYS).map(([id, k]) => ({ context: 'list', ...k, id, hidden: true, isEnabled: () => false, run: () => {} })));

/** 按下的是不是这个键。 */
export function pressed(e: KeyboardEvent | ReactKeyboardEvent, id: ListKey): boolean {
  const key = eventShortcut('nativeEvent' in e ? e.nativeEvent : e);
  return shortcutsOf(getAction(id)!).some((s) => normalizeShortcut(s) === key);
}
