/**
 * 文件标签的扩展点：运行、调试等功能往编辑器装订线与右键菜单里加内容，不必改动文件标签本身。
 * 只在功能登记阶段调用；之后数量不再变化，因此装订线部分可以是 hook。
 */
import { useRef } from 'react';
import type { FileId } from '@/api/contract';
import type { MenuEntry } from '@/ui';
import type { CodeEditorHandle, GutterSlot } from '@/ui/editor';

export interface FileContext {
  file: FileId;
  /** 只读查看的历史版本；工作区文件没有。 */
  rev?: string;
  /** 编辑器中的当前内容。 */
  text: string;
  handle: CodeEditorHandle | null;
}

type GutterHook = (c: FileContext) => GutterSlot | null;
type MenuPart = (files: readonly FileId[], where: 'editor' | 'tree', line?: number) => MenuEntry[];

const gutterHooks: GutterHook[] = [];
const menuParts: MenuPart[] = [];

export const addFileGutter = (h: GutterHook) => void gutterHooks.push(h);
export const addFileMenu = (m: MenuPart) => void menuParts.push(m);

/** 在组件里调用：依次执行全部登记的 hook。各列都没变时返回同一个数组，编辑器不必重新配置。 */
export function useFileGutters(c: FileContext): GutterSlot[] {
  const last = useRef<GutterSlot[]>([]);
  const next = gutterHooks.map((h) => h(c)).filter((s) => s !== null);
  if (next.length !== last.current.length || next.some((s, i) => s !== last.current[i])) last.current = next;
  return last.current;
}

export const fileMenuParts = (files: readonly FileId[], where: 'editor' | 'tree', line?: number): MenuEntry[] => menuParts.flatMap((m) => m(files, where, line));
