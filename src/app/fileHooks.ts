/**
 * 文件标签的扩展点：运行、调试等功能往编辑器装订线与右键菜单里加内容，不必改动文件标签本身。
 * 只在功能登记阶段调用；之后数量不再变化，因此装订线部分可以是 hook。
 */
import { useRef } from 'react';
import type { ComponentType } from 'react';
import type { FileId } from '@/api/contract';
import type { Extension } from '@codemirror/state';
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
type ExtensionHook = (c: FileContext) => Extension | null;
export type MenuFile = FileId & { isDirectory?: boolean };
type MenuPart = (files: readonly MenuFile[], where: 'editor' | 'tree', line?: number) => MenuEntry[];

export interface FilePreview {
  /** 记住显示方式的键。 */
  id: string;
  test: RegExp;
  component: ComponentType<FileContext>;
}
const previews: FilePreview[] = [];
export const addFilePreview = (p: FilePreview) => void previews.push(p);
export const previewFor = (path: string) => previews.find((p) => p.test.test(path));

const gutterHooks: GutterHook[] = [];
const extensionHooks: ExtensionHook[] = [];
const menuParts: MenuPart[] = [];

export const addFileGutter = (h: GutterHook) => void gutterHooks.push(h);
/** 编辑器扩展；返回值须用 useMemo 保持稳定，否则编辑器会反复重新配置。 */
export const addFileExtension = (h: ExtensionHook) => void extensionHooks.push(h);
export const addFileMenu = (m: MenuPart) => void menuParts.push(m);

/** 各项都没变时返回同一个数组，编辑器不必重新配置。 */
function useStable<T>(next: T[]): T[] {
  const last = useRef(next);
  if (next.length !== last.current.length || next.some((s, i) => s !== last.current[i])) last.current = next;
  return last.current;
}

/** 在组件里调用：依次执行全部登记的 hook。 */
export const useFileGutters = (c: FileContext): GutterSlot[] => useStable(gutterHooks.map((h) => h(c)).filter((s) => s !== null));
export const useFileExtensions = (c: FileContext): Extension[] => useStable(extensionHooks.map((h) => h(c)).filter((s) => s !== null));

/** 差异右侧是工作区文件时的右键菜单；line 从 0 起，code 为那一行的内容。 */
type DiffMenuPart = (file: FileId, line: number, code: string) => MenuEntry[];
const diffParts: DiffMenuPart[] = [];
export const addDiffMenu = (m: DiffMenuPart) => void diffParts.push(m);
export const diffMenuParts = (file: FileId, line: number, code: string): MenuEntry[] => diffParts.flatMap((m) => m(file, line, code));

export const fileMenuParts = (files: readonly MenuFile[], where: 'editor' | 'tree', line?: number): MenuEntry[] => menuParts.flatMap((m) => m(files, where, line));
