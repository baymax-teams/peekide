/** 在文件中查找的状态：窗口关掉再打开，条件与结果都还在。 */
import { create } from 'zustand';
import { rpc, toRpcError } from '@/api/client';
import type { FileId, LangTarget, SearchMatch, SearchQuery, SearchResult } from '@/api/contract';
import { saveAllDocuments } from '@/features/history/fileDocument';
import { tr } from '@/i18n';
import { fileKey } from '@/state/changes';
import { activateToolWindow } from '@/state/layout';
import { notify, notifyError } from '@/state/notifications';
import { keepStore, useProject } from '@/state/project';
import { confirm } from '@/ui';

interface State {
  query: SearchQuery;
  replacing: boolean;
  replacement: string;
  result: SearchResult | null;
  /** 结果对应的查询；与 query 不同说明还没更新。 */
  shown: SearchQuery | null;
  busy: boolean;
  error: string | null;
  /** 从结果里移走的，不参与替换。 */
  excluded: ReadonlySet<string>;
  /** 递增以要求聚焦输入框。 */
  focus: number;
  /** 正在看的是某个定义的用法，而不是文字查找的结果。 */
  usages: { name: string; result: SearchResult } | null;
}

const initial: State = { query: { text: '' }, replacing: false, replacement: '', result: null, shown: null, busy: false, error: null, excluded: new Set(), focus: 0, usages: null };
export const useSearch = create<State>(() => initial);
// 搜到一半换走：那次搜索已经取消，换回来重新搜。
keepStore(useSearch, (s) => (s.busy ? { ...s, busy: false, result: null, shown: null } : s));

export const matchKey = (f: FileId, m: Pick<SearchMatch, 'line' | 'column'>) => `${fileKey(f)}\u0000${m.line}:${m.column}`;
export const setQuery = (q: Partial<SearchQuery>) => useSearch.setState((s) => ({ query: { ...s.query, ...q } }));

/** 语言服务器找到的用法，借用查找窗口显示。 */
export function showUsages(name: string, list: readonly LangTarget[]) {
  const files = new Map<string, SearchResult['files'][number]>();
  for (const t of list) {
    const f = files.get(fileKey(t.file)) ?? { file: t.file, matches: [] };
    const indent = t.text.length - t.text.trimStart().length;
    f.matches.push({ line: t.line, column: t.column, length: name.length, text: t.text.trim(), at: Math.max(0, t.column - indent) });
    files.set(fileKey(t.file), f);
  }
  for (const f of files.values()) f.matches.sort((a, b) => a.line - b.line || a.column - b.column);
  useSearch.setState({ usages: { name, result: { files: [...files.values()], total: list.length, truncated: false } }, excluded: new Set() });
  activateToolWindow('search');
}
export const closeUsages = () => useSearch.setState({ usages: null, excluded: new Set() });

export function openSearch(o: { text?: string; dir?: FileId | null; replace?: boolean } = {}) {
  useSearch.setState((s) => ({
    usages: null,
    query: { ...s.query, ...(o.text ? { text: o.text } : null), ...(o.dir !== undefined ? { dir: o.dir ?? undefined } : null) },
    replacing: o.replace ?? s.replacing,
    focus: s.focus + 1,
  }));
  activateToolWindow('search');
}

let running: string | null = null;
let seq = 0;

/** 换了条件时上一次搜索立即作废。 */
export async function runSearch() {
  const project = useProject.getState().project?.id;
  const { query, replacing, replacement } = useSearch.getState();
  if (running) void rpc('app.cancelTask', { taskId: running });
  if (!project || !query.text) {
    running = null;
    useSearch.setState({ result: null, shown: null, busy: false, error: null, excluded: new Set() });
    return;
  }
  const taskId = (running = `search-${Date.now().toString(36)}-${++seq}`);
  useSearch.setState({ busy: true });
  try {
    await saveAllDocuments();
    if (running !== taskId) return;
    const result = await rpc('search.text', { project, query, taskId, replacement: replacing ? replacement : undefined });
    if (running === taskId) useSearch.setState({ result, shown: query, busy: false, error: null, excluded: new Set() });
  } catch (e) {
    if (running === taskId) useSearch.setState({ busy: false, error: toRpcError(e).message, result: null, shown: null });
  } finally {
    if (running === taskId) running = null;
  }
}

/** 结果里还留着的匹配。 */
export function remaining(result: SearchResult, excluded: ReadonlySet<string>) {
  if (!excluded.size) return result.files;
  return result.files.map((f) => ({ ...f, matches: f.matches.filter((m) => !excluded.has(matchKey(f.file, m))) })).filter((f) => f.matches.length);
}

export function exclude(items: readonly { file: FileId; match: SearchMatch }[]) {
  useSearch.setState((s) => ({ excluded: new Set([...s.excluded, ...items.map((i) => matchKey(i.file, i.match))]) }));
}

export async function replace(files: SearchResult['files'], ask: boolean) {
  const project = useProject.getState().project?.id;
  const { shown, replacement, result } = useSearch.getState();
  if (!project || !shown || !files.length) return;
  const n = files.reduce((a, f) => a + f.matches.length, 0);
  if (ask) {
    const more = result?.truncated ? `\n${tr('Only the results listed so far are replaced; search again for the rest.', '只替换已经列出的部分，其余的请再搜索一次。')}` : '';
    const what = replacement ? `“${replacement}”` : tr('nothing', '空内容');
    if (!(await confirm({ title: tr('Replace', '替换'), message: tr(`Replace ${n} occurrences in ${files.length} files with ${what}?`, `将 ${files.length} 个文件中的 ${n} 处替换为${what}？`) + more, okText: tr('Replace', '替换'), type: 'warning' }))) return;
  }
  try {
    await saveAllDocuments();
    const r = await rpc('search.replace', { project, query: shown, replacement, files: files.map((f) => ({ file: f.file, only: f.matches.map((m): [number, number] => [m.line, m.column]) })) });
    if (ask) notify({ content: tr(`Replaced ${r.replaced} occurrences in ${r.files} files`, `已替换 ${r.files} 个文件中的 ${r.replaced} 处`) });
    if (r.skipped.length) notify({ type: 'warning', title: tr('Some Files Were Not Changed', '有文件没有替换'), content: r.skipped.map((s) => `${s.file.path}: ${s.reason}`).join('\n') });
  } catch (e) {
    notifyError(tr('Replace Failed', '替换失败'), e);
  }
  await runSearch();
}

export function initSearch() {
  let last: string | undefined;
  useProject.subscribe((s) => {
    if (s.project?.id === last) return;
    last = s.project?.id;
    if (running) void rpc('app.cancelTask', { taskId: running }).catch(() => {});
    running = null;
    useSearch.setState((x) => ({ ...initial, query: { ...x.query, dir: undefined } }));
  });
}

/** 查找窗口在主窗口与独立窗口之间移动时，条件与结果一起带走。 */
export function giveSearch() {
  const { query, replacing, replacement, result, shown, excluded, usages, focus } = useSearch.getState();
  return { query, replacing, replacement, result, shown, excluded: [...excluded], usages, focus };
}
export function takeSearch(s: ReturnType<typeof giveSearch>) {
  const { excluded, focus, ...rest } = s;
  useSearch.setState((x) => ({ ...rest, excluded: new Set(excluded), focus: Math.max(focus, x.focus) + 1 }));
}
