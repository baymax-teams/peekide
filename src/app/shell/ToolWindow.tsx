import { useState } from 'react';
import type { CSSProperties, ReactNode } from 'react';
import { getAction, shortcutText } from '@/actions/registry';
import { tr } from '@/i18n';
import { canMaximize, toggleMaximized, useLayout } from '@/state/layout';
import type { ToolWindowId } from '@/state/layout';
import { IconButton, Tabs, cx, openContextMenu, openMenuAt } from '@/ui';
import type { MenuEntry, TabItem } from '@/ui';
import { TabContentContext } from '../toolWindowContext';
import { panelId, useViewMode } from '@/state/viewMode';
import { hasSystemMenu } from '@/platform';
import { edgeOf, hideToolWindow, setViewMode, useActiveToolWindow, viewModeText, viewModesFor } from '../toolWindows';
import { useWindowState } from '../window';
import { returnToMain } from '../panelWindows';
import { WindowControls } from './WindowControls';
import { FloatHandles, OverlayHandle, moveFloat, useFloatStyle, useOverlayStyle } from './floating';
import { dragWindow } from './titlebar';

interface Props {
  id: ToolWindowId;
  title: string;
  shown: boolean;
  style: CSSProperties;
  tabs?: TabItem[];
  activeTab?: string | null;
  onSelectTab?: (id: string) => void;
  onCloseTab?: (id: string) => void;
  /** 有页签时仍在前面显示标题（底部 Git 窗口）。 */
  showTitle?: boolean;
  /** 渲染某个标签的内容；没有页签时参数为空串。 */
  render: (tab: string) => ReactNode;
}

/** 工具窗口外框：头部（标题、页签、动作、隐藏）与内容。看过的标签保持挂载。 */
export function ToolWindow({ id, title, shown, style, tabs, activeTab, onSelectTab, onCloseTab, showTitle, render }: Props) {
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const maximized = useLayout((s) => s.maximized === id);
  const growable = useLayout((s) => canMaximize(s, id));
  const edge = edgeOf(id);
  const mode = useViewMode(id);
  const layer = maximized ? 'pinned' : mode;
  const floating = useFloatStyle(id, edge);
  const overlay = useOverlayStyle(edge);
  const front = useActiveToolWindow((s) => s.last === id);
  const fullscreen = useWindowState((s) => s.fullscreen);
  // 独立窗口：标题一行就是窗口的标题栏。
  const alone = panelId === id;
  const current = tabs?.length ? (tabs.find((t) => t.id === activeTab)?.id ?? tabs[0].id) : '';
  const [seen, setSeen] = useState<ReadonlySet<string>>(new Set());
  if (shown && !seen.has(current)) setSeen(new Set([...seen, current]));
  const ids = tabs?.length ? tabs.map((t) => t.id) : [''];

  const sizeText = maximized ? tr('Restore Size', '还原大小') : tr('Maximize', '最大化');

  const windowMenu = (): MenuEntry[] => [
    { text: tr('View Mode', '视图模式'), submenu: viewModesFor(id).map((m) => ({ text: viewModeText(m), checked: m === (alone ? 'window' : mode), run: () => (alone ? returnToMain(m) : setViewMode(id, m)) })) },
    ...(alone ? [] : sizeMenu()),
  ];
  const sizeMenu = (): MenuEntry[] => [
    '-',
    growable && { text: sizeText, shortcut: shortcutText('toolWindow.maximize'), run: () => toggleMaximized(id) },
    layer !== 'float' && {
      text: tr('Resize', '调整大小'),
      submenu: edge === 'bottom' ? ['toolWindow.stretchTop', 'toolWindow.stretchBottom'] : ['toolWindow.stretchLeft', 'toolWindow.stretchRight'],
    },
    '-',
    { text: tr('Hide', '隐藏'), shortcut: shortcutText('toolWindow.hideActive'), run: () => hideToolWindow(id) },
  ];
  const tabMenu = (tab: TabItem): MenuEntry[] => {
    const closable = tabs!.filter((t) => t.closable);
    return [
      { text: tr('Close Tab', '关闭标签'), shortcut: shortcutText('tab.close'), disabled: !tab.closable, run: () => onCloseTab?.(tab.id) },
      { text: tr('Close Other Tabs', '关闭其他标签'), disabled: !closable.some((t) => t.id !== tab.id), run: () => closable.forEach((t) => t.id !== tab.id && onCloseTab?.(t.id)) },
      { text: tr('Close All Tabs', '关闭所有标签'), disabled: !closable.length, run: () => closable.forEach((t) => onCloseTab?.(t.id)) },
      '-',
      ...windowMenu(),
    ];
  };

  return (
    <section
      className="tw island"
      style={shown && layer === 'float' ? { ...style, ...floating, zIndex: front ? 31 : 30 } : shown && layer === 'undock' ? { ...style, ...overlay, zIndex: 20 } : style}
      data-tool-window={id}
      data-view-mode={alone ? 'window' : layer}
      data-maximized={maximized || undefined}
      data-context={`toolWindow ${id}ToolWindow`}
      aria-label={title}
      tabIndex={-1}
      onMouseDown={(e) => {
        // 点击空白处也要让窗口成为活动窗口，但不抢走控件自己的焦点。
        const t = e.target as HTMLElement;
        if (!t.closest('button, input, textarea, select, [tabindex], [contenteditable]:not([contenteditable=false])')?.matches(':not([data-tool-window])')) e.currentTarget.focus({ preventScroll: true });
      }}
    >
      <header
        className={cx('tw-header', alone && hasSystemMenu && !fullscreen && 'titlebar-mac')}
        onPointerDown={layer === 'float' ? (e) => moveFloat(id, e) : undefined}
        onMouseDown={alone ? dragWindow : undefined}
        onDoubleClick={(e) => alone || (e.target as Element).closest('button, .tab') || toggleMaximized(id)}
        onContextMenu={(e) => e.defaultPrevented || openContextMenu(e, windowMenu)}
      >
        {(!tabs?.length || showTitle) && <span className="tw-title">{title}</span>}
        {!!tabs?.length && <Tabs tabs={tabs} active={current} onSelect={onSelectTab!} onClose={onCloseTab} contextMenu={onCloseTab ? tabMenu : undefined} label={title} />}
        <span className="tw-spacer" />
        <div className="tw-buttons">
          <div className="tw-actions" ref={setSlot} />
          <IconButton icon="moreVertical" text={tr('Options', '选项')} onClick={(e) => openMenuAt(e.currentTarget, windowMenu, { placement: 'bottom-end' })} />
          {!alone && growable && <IconButton icon={maximized ? 'shrink' : 'grow'} text={sizeText} shortcut={shortcutText('toolWindow.maximize')} onClick={() => toggleMaximized(id)} />}
          {!alone && <IconButton icon="hide" text={tr('Hide', '隐藏')} shortcut={getAction('toolWindow.hideActive') && shortcutText('toolWindow.hideActive')} onClick={() => hideToolWindow(id)} />}
        </div>
        {alone && !hasSystemMenu && <WindowControls />}
      </header>
      <div className="tw-content">
        {ids.map((t) =>
          seen.has(t) ? (
            <div key={t} className={cx('tw-tab', t !== current && 'tw-tab-hidden')}>
              <TabContentContext value={{ active: shown && t === current, headerSlot: slot }}>{render(t)}</TabContentContext>
            </div>
          ) : null,
        )}
      </div>
      {shown && layer === 'float' && <FloatHandles id={id} />}
      {shown && layer === 'undock' && <OverlayHandle edge={edge} />}
    </section>
  );
}
