/** 变量树的共用部分：按需读取展开的内容、怎么显示、能做什么。变量窗口和“求值”窗口都用它。 */
import { useEffect, useMemo, useRef, useState } from 'react';
import { shortcutText } from '@/actions/registry';
import { rpc, toRpcError } from '@/api/client';
import type { DebugAt } from '@/api/contract';
import { tr } from '@/i18n';
import { services } from '@/services';
import { notifyError } from '@/state/notifications';
import { messageBox, prompt } from '@/ui';
import type { MenuEntry } from '@/ui';
import type { NodeView, TextFragment, TreeState } from '@/ui/tree';
import { at, quiet, setWatches, useDebug } from './store';
import { showTable } from './TableDialog';
import type { Loaded, VarNode } from './variables';

export const evalError = (e: unknown) => {
  const x = toRpcError(e);
  if (x.code === 'threw') return tr(`Threw ${x.message}`, `抛出 ${x.message}`);
  if (x.code === 'invokeTimeout') return tr('The method did not return in time. It may be waiting for a lock held by another suspended thread', '方法没有及时返回，可能在等别的线程持有的锁');
  return x.message;
};

const NONE: Loaded = new Map();

/** 展开着的节点按需读取内容。where 换成另一个对象（重新读过一遍）时，从头读起。 */
export function useVarTree(where: DebugAt | null, state: TreeState, build: (loaded: Loaded) => VarNode[]): VarNode[] {
  const [loaded, setLoaded] = useState<{ where: DebugAt | null; map: Loaded }>({ where: null, map: NONE });
  const pending = useRef<{ where: DebugAt | null; ids: Set<string> }>({ where: null, ids: new Set() });
  const map = loaded.where === where ? loaded.map : NONE;
  const roots = useMemo(() => build(map), [build, map]);
  useEffect(() => {
    if (!where) return;
    if (pending.current.where !== where) pending.current = { where, ids: new Set() };
    const { ids } = pending.current;
    const put = (id: string, list: VarNode['v'][]) => {
      if (pending.current.where === where) setLoaded((l) => ({ where, map: new Map(l.where === where ? l.map : NONE).set(id, list) }));
    };
    const walk = (nodes: readonly VarNode[]) => {
      for (const n of nodes) {
        if (!n.v.ref || !state.isExpanded(n, false)) continue;
        if (!n.children?.[0]?.loading) walk(n.children ?? []);
        else if (!ids.has(n.id)) {
          ids.add(n.id);
          rpc('debug.children', { ...where, ref: n.v.ref }).then(
            (list) => put(n.id, list),
            (e) => quiet(e) || put(n.id, [{ name: evalError(e), type: '', value: '', kind: 'note' }]),
          );
        }
      }
    };
    const check = () => walk(roots);
    check();
    return state.subscribe(check);
  }, [roots, state, where]);
  return roots;
}

async function showText(n: VarNode, ref: string) {
  const now = at();
  if (!now) return;
  try {
    const value = await rpc('debug.text', { ...now, ref });
    await messageBox({ title: n.v.name, type: 'info', message: <pre className="dbg-text selectable">{value}</pre> });
  } catch (e) {
    if (!quiet(e)) notifyError(tr('Cannot Read the Value', '无法读取'), new Error(evalError(e)));
  }
}

/** 返回改成了没有。 */
export async function editValue(n: VarNode): Promise<boolean> {
  const expression = await prompt({ title: tr('Set Value', '修改值'), message: tr(`New value of ${n.v.name} (any expression):`, `${n.v.name} 的新值（可以是任意表达式）：`), value: n.v.value.length < 200 ? n.v.value : '', mono: true, width: 440 });
  const now = at();
  if (expression === undefined || !now) return false;
  try {
    await rpc('debug.setValue', { ...now, target: n.v.set!, expression });
    useDebug.setState((x) => ({ version: x.version + 1 }));
    return true;
  } catch (e) {
    if (!quiet(e)) notifyError(tr('Cannot Set the Value', '无法修改'), new Error(evalError(e)));
    return false;
  }
}

/** 一组变量的名字；闭包后面可能跟着函数名。 */
function scopeName(name: string): string {
  const [kind, ...rest] = name.split(' ');
  const known: Record<string, string> = { closure: tr('closure', '闭包'), module: tr('module', '模块'), class: tr('classes', '类'), entries: tr('entries', '各项'), prototype: tr('prototype', '原型'), Globals: tr('globals', '全局变量'), Exceptions: tr('exception', '异常') };
  return [known[kind] ?? kind, ...rest].join(' ');
}

export const removeWatch = (index: number) => setWatches(useDebug.getState().watches.filter((_, i) => i !== index));

export function varView(n: VarNode): NodeView {
  if (n.loading) return { text: [{ text: '…', gray: true }] };
  const { v } = n;
  if (v.kind === 'note' && v.name === 'noLocals') return { icon: 'info', text: [{ text: tr('Local variables are not in the class file. Compile with -g to see them.', '类文件里没有局部变量信息，编译时加上 -g 才能看到。'), gray: true }] };
  if (v.kind === 'note' && !v.ref) return { text: [{ text: v.name, color: 'var(--fg-error)' }] };
  if (v.kind === 'note') return { text: [{ text: tr('internal fields', '内部字段'), gray: true }, { text: `  ${v.type}`, gray: true }] };
  if (v.kind === 'scope') return { text: [{ text: scopeName(v.name), gray: true }, { text: v.type ? `  ${v.type}` : '', gray: true }] };
  if (v.kind === 'static' && v.ref?.startsWith('static:')) return { text: [{ text: 'static', gray: true }, { text: `  ${v.type}`, gray: true }] };
  if (v.kind === 'more') return { text: [{ text: tr(v.name, `还有 ${v.name.split(' ')[0]} 项`), gray: true }] };
  const parts: TextFragment[] = [{ text: v.name, className: 'dbg-name', main: true }];
  if (n.error) parts.push({ text: `  ${n.error}`, color: 'var(--fg-error)' });
  else parts.push({ text: ' = ' }, { text: v.value, className: n.changed ? 'dbg-value dbg-changed' : 'dbg-value' }, { text: v.type ? `  ${v.type}` : '', gray: true });
  const actions = [
    ...(v.lazy ? [{ id: 'text', title: v.path === undefined ? tr('Call toString()', '调用 toString()') : tr('Run the getter', '运行取值方法'), text: v.path === undefined ? 'toString()' : tr('get value', '取值'), onClick: () => void showText(n, v.lazy!) }] : []),
    // 表格类的一直看得见；普通列表很多，指到才出现。
    ...(v.table ? [{ id: 'table', title: tr('View as Table', '看成表格'), text: tr('table', '表格'), onClick: () => void showTable(v.path), always: /^(DataFrame|Series|ndarray)$/.test(v.type) }] : []),
    ...(v.long ? [{ id: 'long', title: tr('Show the full text', '查看完整内容'), text: tr('full text', '完整内容'), onClick: () => void showText(n, v.long!), always: true }] : []),
    ...(n.watch !== undefined ? [{ id: 'remove', title: tr('Remove Watch', '移除监视'), icon: 'closeSmall', onClick: () => removeWatch(n.watch!) }] : []),
  ];
  return { icon: n.watch !== undefined ? 'search' : undefined, text: parts, actions };
}

/** 没有可做的事的节点（说明、分组）返回 null。evaluate：对这一项求值，写得出表达式的才行；edit：改它的值。 */
export function varMenu(n: VarNode, evaluate: (expression: string) => void, edit: (n: VarNode) => unknown = editValue): MenuEntry[] | null {
  if (n.loading || ['note', 'more', 'scope'].includes(n.v.kind)) return null;
  return [
    { text: tr('Evaluate Expression…', '求值表达式…'), icon: 'evaluate', disabled: !n.path, run: () => evaluate(n.path!) },
    ...(n.v.table ? [{ text: tr('View as Table…', '看成表格…'), run: () => void showTable(n.v.path) }] : []),
    { text: tr('Set Value…', '修改值…'), icon: 'edit', shortcut: shortcutText('list.edit'), disabled: !n.v.set, run: () => void edit(n) },
    { text: tr('Copy Value', '复制值'), icon: 'copy', run: () => services.copyToClipboard(n.v.value) },
    { text: tr('Copy Name', '复制名称'), run: () => services.copyToClipboard(n.v.name) },
    '-',
    n.watch === undefined ? { text: tr('Add to Watches', '加入监视'), disabled: !n.path, run: () => addWatch(n.path!) } : { text: tr('Remove Watch', '移除监视'), shortcut: shortcutText('list.delete'), run: () => removeWatch(n.watch!) },
  ];
}

/** 已经有的只重新求一遍。 */
export function addWatch(expression: string) {
  const { watches } = useDebug.getState();
  if (!watches.includes(expression)) setWatches([...watches, expression]);
  else useDebug.setState((x) => ({ version: x.version + 1 }));
}
