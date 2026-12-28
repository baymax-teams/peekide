/** 把终端接到界面上：随大小变化调整行列，随主题换色。 */
import { useEffect, useRef } from 'react';
import { tr } from '@/i18n';
import { openMenuAt, useThemeKind } from '@/ui';
import { clipboardText } from '@/app/PasteDialog';
import type { TerminalPane } from './pane';

export function TerminalHost({ pane, active, focus }: { pane: TerminalPane; active: boolean; focus?: number }) {
  const host = useRef<HTMLDivElement>(null);
  const theme = useThemeKind((s) => s.dark);
  useEffect(() => {
    const el = host.current!;
    pane.attach(el);
    let t = 0;
    const ro = new ResizeObserver(() => {
      cancelAnimationFrame(t);
      t = requestAnimationFrame(() => pane.fit());
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
      cancelAnimationFrame(t);
      pane.detach();
    };
  }, [pane]);
  useEffect(() => pane.refreshTheme(), [pane, theme]);
  useEffect(() => {
    if (active) requestAnimationFrame(() => pane.focus());
  }, [pane, active, focus]);
  return (
    <div
      ref={host}
      className="term-host"
      // 点进来的焦点归终端；没有 tabIndex 时工具窗口会当成点了空白处，把焦点收走。
      tabIndex={-1}
      data-tool-window-focus={active || undefined}
      onFocus={(e) => e.target === e.currentTarget && pane.focus()}
      onContextMenu={(e) => {
        e.preventDefault();
        openMenuAt({ left: e.clientX, right: e.clientX, top: e.clientY, bottom: e.clientY }, [
          { text: tr('Copy', '复制'), icon: 'copy', disabled: !pane.term.hasSelection(), run: () => pane.copy() },
          { text: tr('Paste', '粘贴'), icon: 'paste', run: async () => pane.term.paste((await clipboardText()) ?? '') },
          { text: tr('Select All', '全选'), run: () => pane.term.selectAll() },
          '-',
          { text: tr('Clear', '清空'), icon: 'delete', run: () => pane.term.clear() },
        ]);
      }}
    />
  );
}
