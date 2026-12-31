/** 登记调试窗口、断点列、动作与菜单。 */
import { EditorView } from '@codemirror/view';
import { useMemo } from 'react';
import { registerActions, shortcutText } from '@/actions/registry';
import { currentFile } from '@/app/actions/git';
import { addFileExtension, addFileGutter, addFileMenu } from '@/app/fileHooks';
import { openFiles } from '@/features/history/target';
import { chosenConfig, isLive, start, stop, useRuns } from '@/features/run/store';
import { tr } from '@/i18n';
import { useLanguagesOff } from '@/state/languages';
import { activateToolWindow, useLayout } from '@/state/layout';
import { useProject } from '@/state/project';
import { registerToolWindow } from '@/state/toolWindows';
import { showAttach, showBreakpoints } from './BreakpointsDialog';
import { DebugView } from './DebugView';
import { oneLine, showEvaluate } from './EvaluateDialog';
import { debugExtension, pathAt, useBreakpointGutter } from './editor';
import { canDebug, control, currentSession, debugLanguage, initDebug, onRestart, showExecutionPoint, toggleBreakpoint, useDebug } from './store';
import { addWatch } from './values';
import './debug.css';

/** 正在编译、还没接上调试器的也算。 */
function useDot() {
  const attached = useDebug((s) => s.sessions.some((x) => x.phase !== 'ended'));
  return useRuns((s) => s.sessions.some((x) => x.debug && isLive(x))) || attached;
}
registerToolWindow({
  id: 'debug', title: () => tr('Debug', '调试'), icon: 'twDebug_20', menuIcon: 'debug', edge: 'bottom', order: 12,
  shortcut: { mac: 'Mod+5', win: 'Alt+5' }, useDot, component: DebugView,
});
addFileGutter(useBreakpointGutter);
addFileExtension(({ file, rev }) => {
  const off = useLanguagesOff();
  return useMemo(() => (rev || !debugLanguage(file.path) ? null : debugExtension({ root: file.root, path: file.path })), [file.root, file.path, rev, off]);
});

const hasProject = () => !!useProject.getState().project;
const phase = () => currentSession()?.phase;
const suspended = () => phase() === 'suspended';
const cursor = () => openFiles.get(useLayout.getState().activeEditor ?? '')?.handle?.cursorLine();
const here = () => {
  const f = currentFile();
  const line = cursor();
  return f && line !== undefined && debugLanguage(f.path) ? { f, line } : null;
};
/** 当前会话对应的运行会话。 */
const run = () => useRuns.getState().sessions.find((s) => s.id === currentSession()?.run);

/** 编辑器里选中的代码；没有选中时是光标处的 `a.b.c`。 */
function expressionHere(): string {
  const focused = document.activeElement?.closest<HTMLElement>('.cm-editor');
  const state = (focused ? EditorView.findFromDOM(focused) : openFiles.get(useLayout.getState().activeEditor ?? '')?.handle?.view)?.state;
  if (!state) return '';
  const { from, to, head } = state.selection.main;
  if (from !== to) return state.sliceDoc(from, to);
  const line = state.doc.lineAt(head);
  return pathAt(line.text, head - line.from)?.text ?? '';
}
addFileMenu((_, where) => {
  if (where !== 'editor' || !suspended()) return [];
  const expression = oneLine(expressionHere());
  return [
    '-',
    { text: tr('Evaluate Expression…', '求值表达式…'), icon: 'evaluate', shortcut: shortcutText('debug.evaluate'), run: () => showEvaluate(expression) },
    { text: tr('Add to Watches', '加入监视'), disabled: !expression, run: () => (addWatch(expression), activateToolWindow('debug')) },
    'debug.executionPoint',
    '-',
  ];
});

registerActions(
  {
    id: 'debug.start', text: () => tr('Debug', '调试'), icon: 'debug', shortcut: { mac: 'Ctrl+D', win: 'Shift+F9' },
    isEnabled: () => {
      const c = chosenConfig();
      return hasProject() && !!c && canDebug(c);
    },
    run: () => {
      const c = chosenConfig();
      if (c) void start({ id: c.id }, { debug: true });
    },
  },
  { id: 'debug.attach', text: () => tr('Attach to Process…', '附加到进程…'), isEnabled: hasProject, run: () => showAttach() },
  { id: 'debug.resume', text: () => tr('Resume Program', '继续运行'), icon: 'resume', shortcut: { mac: 'Mod+Alt+R', win: 'F9' }, isEnabled: suspended, run: control.resume },
  { id: 'debug.pause', text: () => tr('Pause Program', '暂停程序'), icon: 'pause', isEnabled: () => phase() === 'running', run: control.pause },
  { id: 'debug.stop', text: () => tr('Stop', '停止'), icon: 'stopSquare', isEnabled: () => { const s = run(); return !!s && isLive(s); }, run: () => { const s = run(); return s ? stop([s]) : undefined; } },
  { id: 'debug.stepOver', text: () => tr('Step Over', '跳过'), icon: 'stepOver', shortcut: { mac: 'F8', win: 'F8' }, isEnabled: suspended, run: control.over },
  { id: 'debug.stepInto', text: () => tr('Step Into', '进入'), icon: 'stepInto', shortcut: { mac: 'F7', win: 'F7' }, isEnabled: suspended, run: control.into },
  { id: 'debug.stepOut', text: () => tr('Step Out', '跳出'), icon: 'stepOut', shortcut: { mac: 'Shift+F8', win: 'Shift+F8' }, isEnabled: suspended, run: control.out },
  { id: 'debug.runToCursor', text: () => tr('Run to Cursor', '运行到光标处'), icon: 'runToCursor', shortcut: { mac: 'Alt+F9', win: 'Alt+F9' }, isEnabled: () => suspended() && !!here(), run: () => { const h = here(); return h ? control.runTo(h.f, h.line) : undefined; } },
  { id: 'debug.evaluate', text: () => tr('Evaluate Expression…', '求值表达式…'), icon: 'evaluate', shortcut: { mac: 'Alt+F8', win: 'Alt+F8' }, isEnabled: suspended, run: () => showEvaluate(expressionHere()) },
  { id: 'debug.executionPoint', text: () => tr('Show Execution Point', '显示执行点'), icon: 'executionPoint', shortcut: { mac: 'Alt+F10', win: 'Alt+F10' }, isEnabled: suspended, run: showExecutionPoint },
  { id: 'debug.hotSwap', text: () => tr('Recompile and Replace Classes', '重新编译并替换类'), icon: 'hotSwap', isEnabled: () => !!currentSession()?.capabilities?.hotSwap && phase() !== 'ended', run: async () => { const { saveAllDocuments } = await import('@/features/history/fileDocument'); await saveAllDocuments(); await control.hotSwap(); } },
  { id: 'debug.toggleBreakpoint', text: () => tr('Toggle Breakpoint', '设置或删除断点'), icon: 'breakpoint', shortcut: { mac: 'Mod+F8', win: 'Ctrl+F8' }, isEnabled: () => !!here(), run: () => { const h = here(); return h ? toggleBreakpoint(h.f, h.line) : undefined; } },
  { id: 'debug.breakpoints', text: () => tr('View Breakpoints…', '查看断点…'), icon: 'viewBreakpoints', shortcut: { mac: 'Mod+Shift+F8', win: 'Ctrl+Shift+F8' }, isEnabled: hasProject, run: () => showBreakpoints() },
);
onRestart(async (id) => {
  const s = useRuns.getState().sessions.find((x) => x.id === id);
  if (!s) return;
  const saved = useRuns.getState().configs.some((c) => c.id === s.configId);
  await start(saved ? { id: s.configId } : { config: s.config }, { debug: true });
});
initDebug();
