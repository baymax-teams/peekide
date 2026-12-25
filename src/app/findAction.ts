/** Find Action：列出全部动作与设置页，键入即过滤。 */
import { allActions, formatShortcut, isActionEnabled, runAction, shortcutsOf } from '@/actions/registry';
import { inEnglish, tr } from '@/i18n';
import { hasService } from '@/app/serviceUtil';
import { services } from '@/services';
import { useProject } from '@/state/project';
import { getToolWindow } from '@/state/toolWindows';
import { choose, hasLayers } from '@/ui';
import type { ListItem } from '@/ui';
import { settingsPages } from '@/features/settings/pages';

let open = false;

/** 全部动作与设置页。须在弹出搜索框之前求值：此时焦点仍在原来的面板，上下文相关动作的可用状态才正确。 */
export function actionItems(): ListItem<string>[] {
  const actions = allActions()
    .filter((a) => !a.hidden && a.isVisible?.() !== false)
    .map((a): ListItem<string> => {
      const s = shortcutsOf(a)[0];
      return { value: `a:${a.id}`, text: a.text().replace(/…$/, ''), searchText: inEnglish(a.text), icon: a.icon, secondary: a.description?.() ?? (getToolWindow(a.id.replace(/^toolWindow\./, '')) && a.id.startsWith('toolWindow.') ? tr('Tool Window', '工具窗口') : undefined), trailing: s && formatShortcut(s), disabled: !isActionEnabled(a) };
    })
    .sort((a, b) => Number(!!a.disabled) - Number(!!b.disabled) || a.text.localeCompare(b.text));
  const english = inEnglish(settingsPages);
  const pages = settingsPages().map((p, i): ListItem<string> => ({ value: `s:${p.id}`, text: p.title, searchText: english[i].title, icon: 'settings', secondary: p.path, separatorAbove: i === 0 ? tr('Settings', '设置') : undefined }));
  return [...actions, ...pages];
}

export function runActionItem(id: string) {
  if (id.startsWith('a:')) setTimeout(() => runAction(id.slice(2)), 0);
  else void services.openSettings(id.slice(2));
}

export async function findAction() {
  if (open) return;
  open = true;
  try {
    const id = await choose({
      items: actionItems(),
      searchField: true,
      searchPlaceholder: tr('Type action name', '输入操作名称'),
      minWidth: 560,
      maxRows: 16,
      emptyText: tr('Nothing found', '未找到'),
    });
    if (id) runActionItem(id);
  } finally {
    open = false;
  }
}

/** 连按两次 Shift 打开；期间按过其他键或鼠标则不算。 */
export function installDoubleShift() {
  let last = 0;
  let clean = false;
  window.addEventListener(
    'keydown',
    (e) => {
      if (e.key !== 'Shift' || e.repeat || e.ctrlKey || e.metaKey || e.altKey) {
        clean = false;
        last = 0;
      } else clean = true;
    },
    true,
  );
  window.addEventListener('pointerdown', () => ((clean = false), (last = 0)), true);
  window.addEventListener(
    'keyup',
    (e) => {
      if (e.key !== 'Shift' || !clean) return;
      clean = false;
      if (e.timeStamp - last < 400) {
        last = 0;
        if (hasLayers()) return;
        // 打开着项目时连文件、定义一起找。
        if (useProject.getState().project && hasService('quickOpen')) services.quickOpen('all');
        else void findAction();
      } else last = e.timeStamp;
    },
    true,
  );
}
