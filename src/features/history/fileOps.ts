/** 文件树里的新建、改名、移动、复制、粘贴与删除。 */
import { create } from 'zustand';
import { rpc, toRpcError } from '@/api/client';
import type { FileId } from '@/api/contract';
import { joinPath } from '@/app/paths';
import { tr } from '@/i18n';
import { services } from '@/services';
import { activateEditor, closeEditor, useLayout } from '@/state/layout';
import { notifyError } from '@/state/notifications';
import { currentProject } from '@/state/project';
import { confirm, prompt } from '@/ui';
import { FileTab } from './FileTab';
import { freeName, isJavaName, javaFile, nameError, stemRange } from './fileNames';
import type { JavaKind } from './fileNames';
import { fileName } from './format';

export type Item = FileId & { isDirectory?: boolean };

export const parentOf = (path: string) => path.split('/').slice(0, -1).join('/');
const under = (dir: string, name: string) => (dir ? `${dir}/${name}` : name);

/** 剪切或复制的文件；粘贴剪切的内容后清空。 */
export const useFileClipboard = create<{ items: Item[]; cut: boolean }>(() => ({ items: [], cut: false }));

const failed = (title: string, e: unknown) => {
  const err = toRpcError(e);
  notifyError(title, err.code === 'alreadyExists' ? new Error(tr(`“${err.details?.path}” already exists`, `“${err.details?.path}”已存在`)) : err);
};

/** 留意用户有没有新的点击或按键。 */
export function untilInput(then?: () => void) {
  let over = false;
  const stop = () => ['pointerdown', 'keydown'].forEach((t) => window.removeEventListener(t, note, true));
  const note = () => {
    over = true;
    stop();
    then?.();
  };
  ['pointerdown', 'keydown'].forEach((t) => window.addEventListener(t, note, true));
  return { over: () => over, stop };
}

/** 建好、改名之后让文件树显示它，select 为真时选中；由文件树登记。 */
let show: (f: FileId, select: boolean) => void = () => {};
export const onCreated = (f: (file: FileId, select: boolean) => void) => void (show = f);

/**
 * 做完之后在文件树里选中 file；act 返回 false 表示没做成。磁盘通知可能比结果先到，用户已经在新的列表里点了别的，
 * 这时不能把选中抢回来：接着按删除就会删错。
 */
async function thenSelect(file: FileId, act: () => Promise<unknown>) {
  const input = untilInput();
  try {
    if ((await act()) !== false) show(file, !input.over());
  } finally {
    input.stop();
  }
}

export async function newFile(dir: FileId, directory: boolean) {
  const title = directory ? tr('New Directory', '新建目录') : tr('New File', '新建文件');
  const name = await prompt({ title, message: tr('Name:', '名称：'), validate: (v) => nameError(v), width: 360 });
  if (name) await createAt({ root: dir.root, path: under(dir.path, name.trim()) }, title, { directory });
}

export async function newJava(dir: FileId, kind: JavaKind) {
  const title = { class: tr('New Java Class', '新建 Java 类'), interface: tr('New Interface', '新建接口'), enum: tr('New Enum', '新建枚举'), record: tr('New Record', '新建 Record') }[kind];
  const name = await prompt({ title, message: tr('Name:', '名称：'), validate: (v) => (isJavaName(v.trim()) ? null : tr('Not a valid Java identifier', '不是有效的 Java 标识符')), width: 360 });
  if (!name) return;
  const { path, text } = javaFile(dir.path, name.trim(), kind);
  await createAt({ root: dir.root, path }, title, { text });
}

async function createAt(file: FileId, title: string, o: { directory?: boolean; text?: string }) {
  try {
    await thenSelect(file, async () => {
      await rpc('files.create', { project: currentProject().id, file, ...o });
      if (!o.directory) services.openFile({ ref: { kind: 'worktree', ...file } });
    });
  } catch (e) {
    failed(title, e);
  }
}

interface OpenTab {
  id: string;
  file: FileId;
  line?: number;
}
/** 改名后换成新标签的那一个成了当前标签：不是用户要看它，文件树不用跟着选中。 */
let replaced: string | null = null;
export function justReplaced(tab: string | null) {
  const yes = replaced !== null && replaced === tab;
  replaced = null;
  return yes;
}
/** 受影响的已打开文件。关闭时会先保存；有保存不了的就返回 null，操作作罢。 */
async function closeTabs(items: readonly FileId[]): Promise<OpenTab[] | null> {
  const inside = (f: FileId) => items.some((i) => i.root === f.root && (f.path === i.path || f.path.startsWith(`${i.path}/`)));
  const tabs = useLayout.getState().editors.filter((e) => e.component === FileTab && !e.props.rev && inside(e.props.file));
  const out: OpenTab[] = [];
  for (const t of tabs) {
    if (!(await closeEditor(t.id))) {
      reopen(out, (f) => f);
      return null;
    }
    out.push({ id: t.id, file: t.props.file });
  }
  return out;
}
function reopen(tabs: readonly OpenTab[], map: (f: FileId) => FileId) {
  // 焦点留在用户手上的地方，多半是文件树：标签抢走的话，接着按删除会删掉正文里的字。
  for (const t of tabs) services.openFile({ ref: { kind: 'worktree', ...map(t.file) }, quiet: true });
}

/** 改名或移动；打开着的文件跟着换到新位置。 */
async function move(title: string, pairs: { from: Item; to: FileId }[]): Promise<boolean> {
  const active = useLayout.getState().activeEditor;
  const tabs = await closeTabs(pairs.map((p) => p.from));
  if (!tabs) return false;
  const moved = (f: FileId): FileId => {
    const p = pairs.find(({ from }) => from.root === f.root && (f.path === from.path || f.path.startsWith(`${from.path}/`)))!;
    return { root: p.to.root, path: p.to.path + f.path.slice(p.from.path.length) };
  };
  const pick = ({ root, path }: FileId): FileId => ({ root, path });
  let ok = true;
  await thenSelect(pairs[pairs.length - 1].to, async () => {
    try {
      await rpc('files.move', { project: currentProject().id, items: pairs.map((p) => ({ from: pick(p.from), to: pick(p.to) })) });
    } catch (e) {
      ok = false;
      failed(title, e);
    }
    reopen(tabs, ok ? moved : (f) => f);
    // 重新打开会把每个都激活一遍，最后回到原来那个。
    if (active && useLayout.getState().editors.some((e) => e.id === active)) activateEditor(active);
    if (tabs.length) replaced = useLayout.getState().activeEditor;
    return ok;
  });
  return ok;
}

export async function renameItem(item: Item) {
  const old = fileName(item.path);
  const title = item.isDirectory ? tr('Rename Directory', '重命名目录') : tr('Rename File', '重命名文件');
  const name = await prompt({
    title, value: old, selection: stemRange(old, !!item.isDirectory), okText: tr('Rename', '重命名'), width: 400,
    message: tr(`Rename “${old}” to:`, `将“${old}”重命名为：`),
    validate: (v) => (v.includes('/') ? tr('Use Move to change the directory', '要换目录请用“移动”') : nameError(v)),
  });
  if (name && name.trim() !== old) await move(title, [{ from: item, to: { root: item.root, path: under(parentOf(item.path), name.trim()) } }]);
}

/** 选中的目录里再选中它的内容时，只处理外层。 */
export const outermost = <T extends FileId>(items: readonly T[]): T[] => items.filter((a) => a.path && !items.some((b) => b !== a && b.root === a.root && a.path.startsWith(`${b.path}/`)));

export function canMove(items: readonly Item[], dir: FileId): boolean {
  return items.length > 0 && items.every((i) => i.path && !(i.root === dir.root && (parentOf(i.path) === dir.path || dir.path === i.path || dir.path.startsWith(`${i.path}/`))));
}

/** 拖到目录上：先确认，误拖很常见。 */
export async function moveTo(items: readonly Item[], dir: FileId) {
  const list = outermost(items);
  const where = dir.path || fileName(dir.root.replace(/\\/g, '/'));
  const ok = await confirm({
    title: tr('Move', '移动'),
    message: list.length === 1 ? tr(`Move “${fileName(list[0].path)}” to “${where}”?`, `将“${fileName(list[0].path)}”移动到“${where}”？`) : tr(`Move ${list.length} items to “${where}”?`, `将 ${list.length} 项移动到“${where}”？`),
    okText: tr('Move', '移动'),
    doNotAsk: { key: 'files.move' },
  });
  if (ok) await move(tr('Move', '移动'), list.map((from) => ({ from, to: { root: dir.root, path: under(dir.path, fileName(from.path)) } })));
}

export function copyItems(items: readonly Item[], cut: boolean) {
  const list = outermost(items);
  useFileClipboard.setState({ items: list, cut });
  // 同时放进系统剪贴板，可以粘贴到别处当作路径。
  void services.copyToClipboard(list.map((i) => joinPath(i.root, i.path)).join('\n'));
}

export async function paste(dir: FileId) {
  const { items, cut } = useFileClipboard.getState();
  if (!items.length) return;
  if (cut) {
    if (canMove(items, dir) && (await move(tr('Paste', '粘贴'), items.map((from) => ({ from, to: { root: dir.root, path: under(dir.path, fileName(from.path)) } }))))) useFileClipboard.setState({ items: [], cut: false });
    return;
  }
  try {
    const project = currentProject().id;
    const taken = new Set((await rpc('files.list', { project, ...dir })).map((e) => e.name.toLowerCase()));
    const pairs = items.map((i) => {
      const name = freeName(fileName(i.path), !!i.isDirectory, taken);
      taken.add(name.toLowerCase());
      return { from: { root: i.root, path: i.path }, to: { root: dir.root, path: under(dir.path, name) } };
    });
    await thenSelect(pairs[pairs.length - 1].to, () => rpc('files.copy', { project, items: pairs }));
  } catch (e) {
    failed(tr('Paste', '粘贴'), e);
  }
}

export async function deleteItems(items: readonly Item[]) {
  const list = outermost(items);
  if (!list.length) return;
  const name = fileName(list[0].path);
  const ok = await confirm({
    title: tr('Delete', '删除'),
    message: list.length > 1 ? tr(`Move ${list.length} items to the recycle bin?\n\n${names(list)}`, `将 ${list.length} 项移到回收站？\n\n${names(list)}`) : list[0].isDirectory ? tr(`Move the directory “${name}” and everything in it to the recycle bin?`, `将目录“${name}”及其全部内容移到回收站？`) : tr(`Move “${name}” to the recycle bin?`, `将“${name}”移到回收站？`),
    type: 'warning', okText: tr('Delete', '删除'), danger: true,
  });
  if (!ok) return;
  const tabs = await closeTabs(list);
  if (!tabs) return;
  try {
    await rpc('files.trash', { project: currentProject().id, files: list.map(({ root, path }) => ({ root, path })) });
  } catch (e) {
    reopen(tabs, (f) => f);
    failed(tr('Delete', '删除'), e);
  }
}
const names = (list: readonly Item[]) => list.slice(0, 8).map((i) => i.path).join('\n') + (list.length > 8 ? '\n…' : '');
