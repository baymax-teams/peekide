/** 把其他 IDE 里给项目配好的东西带过来：SDK、Maven 设置、运行配置。 */
import { rpc } from '@/api/client';
import type { Commands } from '@/api/contract';
import { runActionLater } from '@/app/actions/util';
import { displayPath, samePath } from '@/app/paths';
import { openProjectPath } from '@/app/projects';
import { chooseConfig, reloadRuns, useRuns } from '@/features/run/store';
import { importConfigs } from '@/features/run/editor';
import { kindTitle } from '@/features/sdk/model';
import { without } from '@/host';
import { tr } from '@/i18n';
import { notify, notifyError } from '@/state/notifications';
import { useProject } from '@/state/project';
import { getSettings, patchSettings, setUiState, useSettingsStore } from '@/state/settings';
import { panelId } from '@/state/viewMode';

type Setup = Commands['ide.setup']['result'];
type Done = Commands['ide.import']['result'];

/** 要带设置过来的项目目录。它可能在另一个窗口里打开，所以记在共用的界面状态里，由打开它的那个窗口来做。 */
const PENDING = 'ide.pending';
/** 已经问过要不要带过来的项目。 */
const ASKED = 'ide.asked';

const list = (parts: (string | false | undefined)[]) => parts.filter(Boolean).join(tr(', ', '、'));

/** 会带来什么，例如 “JDK 17、Maven 设置、16 个运行配置”。 */
export function describe(s: Pick<Setup, 'sdks' | 'maven'> & { configs: number }): string {
  return list([
    ...s.sdks.filter((x) => x.home).map((x) => `${kindTitle(x.kind)}${/^[\d.]+$/.test(x.name) ? ` ${x.name}` : ''}`),
    !!(s.maven.settings || s.maven.localRepository) && tr('Maven settings', 'Maven 设置'),
    s.configs > 0 && tr(`${s.configs} run configurations`, `${s.configs} 个运行配置`),
  ]);
}

/** 导入之后的说明：带来了什么，哪些没有。 */
export function report(r: Done): { title: string; content: string; warning: boolean } {
  const got = list([
    ...r.sdks.map((s) => `${kindTitle(s.kind)} ${s.version}`),
    r.maven.settings && tr('Maven settings file', 'Maven settings 文件'),
    r.maven.localRepository && tr('local repository', '本地仓库'),
    r.configs > 0 && tr(`${r.configs} run configurations`, `${r.configs} 个运行配置`),
  ]);
  const kinds = [...new Set(r.unsupported.map((u) => u.kind))];
  const replaced = r.lost.filter((l) => l.lost.some((x) => x.what === 'sdk')).length;
  const before = r.lost.filter((l) => l.lost.some((x) => x.what === 'before')).length;
  const missed = [
    ...r.missing.map((m) => tr(`${kindTitle(m.kind)} “${m.name}” is no longer on this computer. The one found here is used instead`, `那边指定的 ${kindTitle(m.kind)}“${displayPath(m.name)}”已经不在这台电脑上，改用本机找到的`)),
    replaced > 0 && tr(`${replaced} configurations asked for an SDK that was not found. They use the one of the project`, `${replaced} 个运行配置指定的 SDK 没有找到，改用项目的`),
    before > 0 && tr(`Some tasks before launch of ${before} configurations were left out`, `${before} 个运行配置有启动前任务没能带过来`),
    r.unsupported.length > 0 && tr(`${r.unsupported.length} configurations are of kinds not supported here: ${kinds.join(', ')}`, `${r.unsupported.length} 个运行配置的类型不支持：${kinds.join('、')}`),
  ].filter(Boolean);
  return {
    title: got ? tr('Settings Imported', '已带入设置') : tr('Nothing New to Import', '没有新的内容可以带入'),
    content: [got, ...missed].filter(Boolean).join('\n'),
    warning: missed.length > 0,
  };
}

async function bring() {
  const project = useProject.getState().project;
  if (!project) return;
  try {
    const r = await rpc('ide.import', { project: project.id });
    await reloadRuns();
    const chosen = useRuns.getState().configs.find((c) => c.name === r.selected);
    if (chosen) chooseConfig(chosen);
    const { title, content, warning } = report(r);
    notify({ key: 'ide.import', type: warning ? 'warning' : 'info', title, content, actions: r.configs ? [{ text: tr('Run Configurations…', '运行配置…'), run: () => void runActionLater('run.edit') }] : [] });
  } catch (e) {
    notifyError(tr('Import Failed', '导入失败'), e);
  }
}

/** 打开从列表里选的项目；settings 为真时连同那边的设置一起。 */
export async function openFromIde(path: string, settings: boolean) {
  const here = useProject.getState().project;
  if (settings) await patchSettings({ ui: { [PENDING]: path } });
  if (here && samePath(here.path, path)) return void check();
  const opened = await openProjectPath(path);
  if (!opened && settings) setUiState(PENDING, undefined);
}

const pending = () => useSettingsStore.getState().settings?.ui[PENDING] as string | undefined;
let busy = false;

/** 这个窗口的项目是不是正等着带入设置；不是的话，第一次打开时提示一声。 */
async function check() {
  const project = useProject.getState().project;
  if (!project || busy) return;
  busy = true;
  try {
    const want = pending();
    if (want && samePath(want, project.path)) {
      setUiState(PENDING, undefined);
      asked(project.id);
      return await bring();
    }
    const known = (getSettings().ui[ASKED] as string[] | undefined) ?? [];
    if (known.includes(project.id)) return;
    await reloadRuns();
    if (useRuns.getState().configs.length) return;
    const s = await rpc('ide.setup', { project: project.id });
    const configs = s.items.filter((i) => !i.temporary).length;
    if (!configs || useProject.getState().project?.id !== project.id) return;
    asked(project.id);
    notify({
      key: 'ide.offer', title: tr('Set Up in Another IDE', '这个项目在其他 IDE 里配置过'), content: tr(`Found ${describe({ ...s, configs })}`, `找到：${describe({ ...s, configs })}`),
      actions: [{ text: tr('Import', '全部带入'), run: () => bring() }, { text: tr('Choose…', '挑选…'), run: () => void importConfigs() }],
    });
  } catch {
    // 只是顺带提示，读不出来就算了。
  } finally {
    busy = false;
  }
}
const asked = (id: string) => setUiState(ASKED, [...((getSettings().ui[ASKED] as string[] | undefined) ?? []).filter((x) => x !== id), id].slice(-300));

export function initIde() {
  if (panelId || without('desktop')) return;
  useProject.subscribe((s, prev) => s.ready && (!prev.ready || s.project?.id !== prev.project?.id) && void check());
  // 项目已经在这个窗口里开着，从别的窗口选中了它。
  useSettingsStore.subscribe((s, prev) => s.settings?.ui[PENDING] !== prev.settings?.ui[PENDING] && s.settings?.ui[PENDING] && useProject.getState().ready && void check());
}
