/** “求值”窗口：看一个表达式在程序停下的地方是什么值，对象可以展开，改一改再求。 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { pressed } from '@/actions/listKeys';
import { rpc } from '@/api/client';
import type { DebugAt, DebugVar } from '@/api/contract';
import { tr } from '@/i18n';
import { openDialog } from '@/state/dialogs';
import type { DialogProps } from '@/state/dialogs';
import { Dialog, EmptyState, IconButton, TextField, openMenuAt } from '@/ui';
import { Tree, TreeState } from '@/ui/tree';
import { at, useDebug } from './store';
import { addWatch, editValue, evalError, useVarTree, varMenu, varView } from './values';
import { buildVars, hasEffects } from './variables';
import type { Loaded, VarNode } from './variables';
import './debug.css';

interface Result {
  at: DebugAt;
  expression: string;
  value?: DebugVar;
  error?: string;
}
const NO_CHANGES: ReadonlyMap<string, string> = new Map();

function EvaluateDialog({ initial, start, close }: DialogProps<void> & { initial: string; start: boolean }) {
  const [text, setText] = useState(initial);
  const [result, setResult] = useState<Result | null>(null);
  const [busy, setBusy] = useState(false);
  const [state] = useState(() => new TreeState());
  /** 求过的表达式，在里面前后翻。 */
  const [past, setPast] = useState<{ list: string[]; at: number }>({ list: [], at: -1 });
  const turn = useRef(0);
  const input = useRef<HTMLInputElement>(null);
  const expression = text.trim();
  const run = async (expression = text.trim(), remember = true) => {
    const here = at();
    if (!expression || !here) return;
    if (remember) setPast((p) => (p.list[p.at] === expression ? p : { list: [...p.list.slice(0, p.at + 1), expression], at: p.at + 1 }));
    const mine = ++turn.current;
    setBusy(true);
    const next: Result = { at: here, expression };
    try {
      next.value = await rpc('debug.evaluate', { ...here, expression });
      // 求值可能改了程序里的东西，变量窗口要重新读。
      useDebug.setState((s) => ({ version: s.version + 1 }));
    } catch (e) {
      next.error = evalError(e);
    }
    if (mine !== turn.current) return;
    setBusy(false);
    setResult(next);
  };
  useEffect(() => void (start && run()), []);
  /** 换成另一个表达式马上求：对结果里的某一项接着求，或者翻回以前的。 */
  const go = (next: string, remember = true) => {
    setText(next);
    void run(next, remember);
    input.current?.focus();
  };
  const turnTo = (i: number) => {
    if (!past.list[i]) return;
    setPast((p) => ({ ...p, at: i }));
    go(past.list[i], false);
  };
  /** 改完再读一遍，看到的才是新值。带调用的不能重新执行（那会再下一次单），只重读里面的内容。 */
  const edit = async (n: VarNode) => {
    if (!(await editValue(n)) || !result) return;
    if (hasEffects(result.expression)) setResult({ ...result, at: { ...result.at } });
    else await run(result.expression, false);
  };
  const build = useCallback(
    (loaded: Loaded): VarNode[] => (result?.value ? buildVars([{ ...result.value, name: result.expression }], loaded, NO_CHANGES).map((n) => ({ ...n, path: result.expression })) : []),
    [result],
  );
  const roots = useVarTree(result?.at ?? null, state, build);
  // 只有一个结果，能展开就直接展开。
  useEffect(() => {
    if (roots[0]?.children) state.setExpanded([roots[0].id], true);
  }, [result]);
  return (
    <Dialog
      title={tr('Evaluate', '求值')} width={560} height={360} resizable
      okText={tr('Evaluate', '求值')} okDisabled={!expression || busy} onOk={() => run()} cancelText={tr('Close', '关闭')}
      extraButtons={[{ text: tr('Add to Watches', '加入监视'), disabled: !expression, run: () => (addWatch(expression), close()) }]}
    >
      <div className="dbg-eval">
        <div className="dbg-eval-line">
          <IconButton icon="arrowLeft" text={tr('Previous Expression', '上一个表达式')} disabled={past.at < 1} onClick={() => turnTo(past.at - 1)} />
          <IconButton icon="arrowRight" text={tr('Next Expression', '下一个表达式')} disabled={past.at >= past.list.length - 1} onClick={() => turnTo(past.at + 1)} />
          <TextField ref={input} value={text} onChange={setText} width="100%" mono autoFocus selectOnFocus aria-label={tr('Expression', '表达式')} placeholder={tr('Expression', '表达式')} />
        </div>
        <div className="dbg-tree">
          {result?.error ? <pre className="dbg-text dbg-bad selectable">{result.error}</pre> : (
            <Tree<VarNode>
              roots={roots} state={state} view={varView} defaultExpanded={false} multi={false} searchText={(n) => n.v.name} ariaLabel={tr('Result', '结果')}
              onActivate={(n) => !n.v.ref && !!n.v.set && (void edit(n), true)}
              onKeyDown={(e, [n]) => {
                if (!pressed(e, 'list.edit') || !n?.v.set) return;
                void edit(n);
                e.preventDefault();
              }}
              onContextMenu={({ x, y, node }) => {
                const menu = node && varMenu(node, go, edit);
                if (menu) openMenuAt({ left: x, right: x, top: y, bottom: y }, menu);
              }}
              empty={<EmptyState lines={[busy ? tr('Evaluating…', '正在求值…') : tr('Type an expression and press Enter', '输入表达式，按回车求值')]} />}
            />
          )}
        </div>
      </div>
    </Dialog>
  );
}

/** 选中的一段可能跨行、带缩进；表达式里换行与空格没有区别。 */
export const oneLine = (text: string) => text.trim().replace(/\s*\r?\n\s*/g, ' ');

/** 代码里选中的一段可能会改数据、删东西，先给用户看，按回车才执行。 */
export const showEvaluate = (expression = '') => openDialog(EvaluateDialog, { initial: oneLine(expression), start: false });
/** 对变量窗口里已经列出来的一项求值，只是读它，马上显示。 */
export const showValue = (expression: string) => openDialog(EvaluateDialog, { initial: oneLine(expression), start: true });
