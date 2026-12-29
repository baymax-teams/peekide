/** 登记运行窗口、主工具栏控件与相关动作。 */
import { registerActions } from '@/actions/registry';
import { rpc } from '@/api/client';
import { currentFile } from '@/app/actions/git';
import { registerSlot } from '@/app/slots';
import { tr } from '@/i18n';
import { notify } from '@/state/notifications';
import { currentProject, useProject } from '@/state/project';
import { registerToolWindow } from '@/state/toolWindows';
import { choose } from '@/ui';
import { RunView } from './RunView';
import { showPorts } from './PortsDialog';
import { analyzeStack } from './StackTab';
import { RunWidget } from './RunWidget';
import { hintJdk } from './SdkChip';
import { editConfig } from './editor';
import { registerRunGutter } from './gutter';
import { chosenConfig, initRuns, isLive, isRun, start, stop, useRuns } from './store';
import { stateIcon } from './text';

registerToolWindow({
  id: 'run', title: () => tr('Run', '运行'), icon: 'twRun_20', menuIcon: 'run', edge: 'bottom', order: 10,
  shortcut: { mac: 'Mod+4', win: 'Alt+4' }, useDot: () => useRuns((s) => s.sessions.some((x) => isRun(x) && isLive(x))), component: RunView,
  detachable: { give: () => useRuns.getState().selected, take: (selected: string) => useRuns.setState({ selected }) },
});
registerSlot('runWidget', RunWidget);

const hasProject = () => !!useProject.getState().project;
const live = () => useRuns.getState().sessions.filter(isLive);

async function runCurrent() {
  const file = currentFile();
  if (!file) return;
  const config = await rpc('run.forFile', { project: currentProject().id, file });
  if (config) await start({ config, keep: true });
  else notify({ type: 'warning', key: 'run.current', content: tr(`“${file.path}” is not something that can be run`, `“${file.path}”不是可以直接运行的文件`) });
}

/** 只有一个在运行时直接停止，否则先选。 */
async function stopSome() {
  const l = live();
  if (l.length < 2) return stop(l);
  const id = await choose<string>({ title: tr('Stop', '停止'), items: [...l.map((s) => ({ value: s.id, text: s.name, icon: stateIcon(s) })), { value: '*', text: tr('Stop All', '全部停止') }] });
  if (id) await stop(id === '*' ? l : l.filter((s) => s.id === id));
}

registerActions(
  { id: 'run.run', text: () => tr('Run', '运行'), icon: 'run', shortcut: { mac: 'Ctrl+R', win: 'Shift+F10' }, isEnabled: hasProject, run: () => { const c = chosenConfig(); return c ? void start({ id: c.id }) : void editConfig(null); } },
  { id: 'run.current', text: () => tr('Run Current File', '运行当前文件'), icon: 'run', shortcut: { mac: 'Ctrl+Shift+R', win: 'Ctrl+Shift+F10' }, isEnabled: () => hasProject() && !!currentFile(), run: runCurrent },
  { id: 'run.stop', text: () => tr('Stop', '停止'), icon: 'stopSquare', shortcut: { mac: 'Mod+F2', win: 'Ctrl+F2' }, isEnabled: () => live().length > 0, run: stopSome },
  { id: 'run.stack', text: () => tr('Analyze Stack Trace…', '分析堆栈…'), icon: 'stackFold', isEnabled: hasProject, run: analyzeStack },
  { id: 'run.ports', text: () => tr('Ports in Use…', '端口占用…'), icon: 'ports', run: () => void showPorts() },
  { id: 'run.edit', text: () => tr('Edit Run Configurations…', '编辑运行配置…'), icon: 'edit', isEnabled: hasProject, run: () => editConfig(chosenConfig()?.id ?? null) },
);
registerRunGutter();
initRuns();
useRuns.subscribe((s, p) => {
  for (const x of s.sessions) if (x.sdks?.length && !p.sessions.find((o) => o.id === x.id)?.sdks?.length) void hintJdk(x).catch(() => {});
});
