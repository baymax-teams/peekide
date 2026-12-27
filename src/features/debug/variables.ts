/** 变量树的数据：按需展开，跨越单步保持展开状态，标出变化的值。 */
import type { DebugAt, DebugVar } from '@/api/contract';
import type { TreeNodeLike } from '@/ui/tree';

export interface VarNode extends TreeNodeLike<VarNode> {
  v: DebugVar;
  /** 监视的表达式；index 为在列表中的位置。 */
  watch?: number;
  error?: string;
  /** 与上次停下时不同。 */
  changed?: boolean;
  loading?: boolean;
  /** 顶层变量名起的写法，用来加入监视；数组、集合的元素写不出时为空。 */
  path?: string;
}

/** 展开后的内容；键为节点编号。 */
export type Loaded = ReadonlyMap<string, DebugVar[]>;

const pathOf = (parent: VarNode | null, v: DebugVar): string | undefined => {
  if (v.path !== undefined) return v.path;
  // 其余的是按 Java 的写法拼；调试器自己会给路径时，没给就是写不出。
  if (v.kind === 'scope' || parent?.v.path !== undefined || parent?.v.kind === 'scope') return undefined;
  if (!parent) return v.kind === 'note' || v.kind === 'static' ? undefined : v.name;
  if (v.kind === 'element' && parent.path && parent.v.ref?.startsWith('arr:')) return `${parent.path}[${v.name}]`;
  if (v.kind === 'element' && parent.path && parent.v.ref?.startsWith('list:')) return `${parent.path}.get(${v.name})`;
  if (v.kind === 'field' && parent.path) return `${parent.path}.${v.name}`;
  if (v.kind === 'static' && !parent.path) return v.ref?.startsWith('static:') ? undefined : v.name;
  return undefined;
};

export function buildVars(vars: readonly DebugVar[], loaded: Loaded, before: ReadonlyMap<string, string>, parent: VarNode | null = null): VarNode[] {
  const used = new Map<string, number>();
  const out: VarNode[] = [];
  for (const v of vars) {
    // “还有 N 项”展开后直接接在后面。
    const key = `${parent?.id ?? ''}/${v.kind === 'more' ? 'more' : v.name}`;
    const n = used.get(key) ?? 0;
    used.set(key, n + 1);
    const id = n ? `${key}#${n}` : key;
    const node: VarNode = { id, v, path: pathOf(parent, v), changed: before.has(id) && before.get(id) !== v.value };
    if (v.ref) {
      const kids = loaded.get(id);
      if (v.kind === 'more' && kids) {
        out.push(...buildVars(kids, loaded, before, parent));
        continue;
      }
      node.children = kids ? buildVars(kids, loaded, before, node) : [{ id: `${id}/…`, v: { name: '', type: '', value: '', kind: 'note' }, loading: true }];
    }
    out.push(node);
  }
  return out;
}

export function flatten(nodes: readonly VarNode[], out = new Map<string, string>()): Map<string, string> {
  for (const n of nodes) {
    if (!n.loading) out.set(n.id, n.v.value);
    flatten(n.children ?? [], out);
  }
  return out;
}
export const sameAt = (a: DebugAt | null, b: DebugAt | null) => a?.session === b?.session && a?.stop === b?.stop && a?.thread === b?.thread && a?.frame === b?.frame;
