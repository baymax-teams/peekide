/** 自绘标题栏的行为：空白处拖动窗口，双击最大化（macOS 遵循系统设置），Windows 右键出系统菜单。 */
import type { MouseEvent } from 'react';
import { isTauri } from '@/api/client';
import { showSystemMenu, toggleMaximizeWindow } from '../window';

export const INTERACTIVE = 'button, input, a, select, textarea, [role=button], [role=menubar], [role=tab], [data-no-drag]';

export function dragWindow(e: MouseEvent) {
  if (e.button !== 0 || !isTauri || (e.target as Element).closest(INTERACTIVE)) return;
  // 双击的第二下不能启动拖动，否则收不到 dblclick。Chromium 的 pointerdown 不带点击次数，只能用 mousedown。
  if (e.detail === 2) return void toggleMaximizeWindow();
  void import('@tauri-apps/api/window').then(({ getCurrentWindow }) => getCurrentWindow().startDragging());
}
export function titleBarMenu(e: MouseEvent) {
  if ((e.target as Element).closest(INTERACTIVE)) return;
  e.preventDefault();
  void showSystemMenu(e.clientX, e.clientY);
}
