/** “表格”窗口：把 DataFrame、数组、字典列表看成行列，滚到哪里读到哪里。表达式可以改，例如先筛选再看。 */
import { useEffect, useMemo, useRef, useState } from 'react';
import { rpc, toRpcError } from '@/api/client';
import type { DebugAt, DebugTable } from '@/api/contract';
import { tr } from '@/i18n';
import { services } from '@/services';
import { openDialog } from '@/state/dialogs';
import type { DialogProps } from '@/state/dialogs';
import { Dialog, EmptyState, TextField, openMenuAt } from '@/ui';
import { AsyncRowSource, VirtualTable } from '@/ui/list';
import type { Column } from '@/ui/list';
import { oneLine } from './EvaluateDialog';
import { at } from './store';
import { evalError } from './values';
import './debug.css';

interface Row {
  index: string;
  cells: string[];
}
interface Shown {
  table: DebugTable;
  source: AsyncRowSource<Row>;
  /** 翻页会把表达式再执行一遍，而且每次结果可能不同。 */
  again: boolean;
}
const PAGE = 100;
/** 每次要新的一页都得重新算一遍表达式。带调用的（`df.sample(500)`）每次结果可能不同，第一次就取到上限，超出的才翻页。 */
const FIRST = 500;
const calls = (expression: string) => expression.includes('(');
const rowsOf = (t: DebugTable): Row[] => t.rows.map((cells, i) => ({ index: t.index[i], cells }));

/** 表头也要放得下，但一个很长的列名不该把别的列挤出去。 */
const headWidth = (title: string) => Math.min(200, 20 + [...title].reduce((n, c) => n + (c > '\u2e80' ? 13 : 7.5), 0));

function tableError(e: unknown): string {
  const x = toRpcError(e);
  if (x.code === 'notTable') return tr(`This value cannot be shown as a table: ${x.message}`, `这个值不能看成表格：${x.message}`);
  if (x.code === 'unsupported') return tr('Tables are available when debugging Python and JavaScript', '调试 Python、JavaScript 时才能看成表格');
  return evalError(e);
}

async function read(here: DebugAt, expression: string, onError: (e: unknown) => void): Promise<Shown> {
  const page = (from: number, count: number) => rpc('debug.table', { ...here, expression, from, count });
  const size = calls(expression) ? FIRST : PAGE;
  const table = await page(0, size);
  let first: Row[] | null = rowsOf(table);
  const source = new AsyncRowSource<Row>({
    pageSize: size, maxPages: (50 * PAGE) / size, onError,
    load: async (from, count) => {
      if (from || !first) return rowsOf(await page(from, count));
      const rows = first;
      first = null;
      return rows;
    },
  });
  source.setView(1, table.total);
  return { table, source, again: calls(expression) && table.total > size };
}

function TableDialog({ initial, close }: DialogProps<void> & { initial: string }) {
  const [text, setText] = useState(initial);
  const [shown, setShown] = useState<Shown | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const turn = useRef(0);
  const expression = text.trim();
  const run = async () => {
    const here = at();
    if (!expression || !here) return;
    const mine = ++turn.current;
    setBusy(true);
    const fail = (e: unknown) => mine === turn.current && setError(tableError(e));
    try {
      const next = await read(here, expression, fail);
      if (mine !== turn.current) return;
      setShown(next);
      setError(null);
    } catch (e) {
      fail(e);
    }
    if (mine === turn.current) setBusy(false);
  };
  useEffect(() => void run(), []);
  const table = shown?.table;
  const columns = useMemo<Column<Row>[]>(
    () => [
      { id: 'index', title: '', text: (r) => r.index, render: (r) => r.index, cellClass: 'dbg-index', align: 'right', minWidth: 40, maxAutoWidth: 200, reorderable: false },
      ...(table?.columns ?? []).map((title, i): Column<Row> => ({
        id: `c${i}`, title, align: table!.numeric[i] ? 'right' : 'left', minWidth: headWidth(title), maxAutoWidth: 320, padding: 20,
        text: (r) => r.cells[i], render: (r) => <span className="ellipsis" title={r.cells[i].length > 40 ? r.cells[i] : undefined}>{r.cells[i]}</span>,
      })),
    ],
    [table],
  );
  const size = table && [
    tr(`${table.type}: ${table.total} × ${table.width}`, `${table.type}：${table.total} 行 × ${table.width} 列`),
    ...(table.width > table.columns.length ? [tr(`the first ${table.columns.length} columns are shown`, `只显示前 ${table.columns.length} 列`)] : []),
    ...(shown.again ? [tr('scrolling evaluates the expression again', '往下滚动会重新执行这个表达式')] : []),
  ].join(tr(', ', '，'));
  return (
    <Dialog
      title={tr('Table', '表格')} width={820} height={520} resizable sizeKey="debugTable" okText={tr('Evaluate', '求值')} okDisabled={!expression || busy} onOk={run} cancelText={tr('Close', '关闭')} onCancel={() => close()}
      footerLeft={<span className="secondary">{size}</span>}
    >
      <div className="dbg-eval">
        <TextField value={text} onChange={setText} width="100%" mono autoFocus selectOnFocus aria-label={tr('Expression', '表达式')} placeholder={tr('Expression, for example df[df.qty > 5]', '表达式，例如 df[df.qty > 5]')} />
        <div className="dbg-table">
          {error ? <pre className="dbg-text dbg-bad selectable">{error}</pre> : !shown ? <EmptyState lines={[busy ? tr('Evaluating…', '正在求值…') : '']} /> : (
            <VirtualTable<Row>
              key={turn.current} columns={columns} source={shown.source} horizontalScroll ariaLabel={tr('Table', '表格')} empty={<EmptyState lines={[tr('No rows', '没有内容')]} />}
              onContextMenu={({ x, y, row: at }) => {
                const row = at === null ? undefined : shown.source.get(at);
                if (!row) return;
                const cell = document.elementFromPoint(x, y)?.closest('.vt-cell');
                const col = [...(cell?.parentElement?.children ?? [])].indexOf(cell!) - 1;
                openMenuAt({ left: x, right: x, top: y, bottom: y }, [
                  { text: tr('Copy Cell', '复制单元格'), icon: 'copy', disabled: col < 0, run: () => services.copyToClipboard(row.cells[col]) },
                  { text: tr('Copy Row', '复制整行'), run: () => services.copyToClipboard(row.cells.join('\t')) },
                  { text: tr('Copy Column Name', '复制列名'), disabled: col < 0, run: () => services.copyToClipboard(shown.table.columns[col]) },
                ]);
              }}
            />
          )}
        </div>
      </div>
    </Dialog>
  );
}

export const showTable = (expression = '') => openDialog(TableDialog, { initial: oneLine(expression) });
