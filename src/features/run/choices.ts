/** 运行前要用户选的，例如哪台设备；以及第一次运行陌生位置的 SDK 时问一句。 */
import { rpc, toRpcError } from '@/api/client';
import type { RunChoice, RunConfig } from '@/api/contract';
import { kindTitle } from '@/features/sdk/model';
import { tr } from '@/i18n';
import { declaredRun, extText } from '@/state/extensions';
import { notifyError } from '@/state/notifications';
import { useProject } from '@/state/project';
import { runTask } from '@/state/tasks';
import { choose, confirm } from '@/ui';

/** 同意后记住这个位置，返回是否同意。 */
export async function confirmSdk(d: { kind: string; path: string }): Promise<boolean> {
  const title = kindTitle(d.kind);
  const ok = await confirm({
    title: tr(`Run ${title} from This Folder?`, `运行这个目录里的 ${title}？`),
    message: tr(`The project asks for ${title} from a folder that this computer does not know yet. It may have come with the project. Run it only if you trust it:\n\n${d.path}`, `项目要用的 ${title} 在一个本机没有登记过的目录里，可能是跟着项目来的。确认信得过再运行：\n\n${d.path}`),
    type: 'warning',
    okText: tr('Run It', '允许运行'),
  });
  if (ok) await rpc('sdk.approve', { path: d.path });
  return !!ok;
}

const fieldOf = (type: string, field: string) => declaredRun(type)?.fields.find((f) => f.key === field);
/** 怎么称呼这一栏，例如“设备”。 */
export function choiceTitle(type: string, field: string): string {
  const f = fieldOf(type, field);
  return f ? extText(f.title ?? f.label).replace(/[:：]$/, '') : field;
}

/** 列出可以选的，让用户选一个；取消、出错时返回 undefined。 */
export async function pickChoice(config: Omit<RunConfig, 'id'>, field: string, now?: string, anchor?: Element): Promise<RunChoice | undefined> {
  const project = useProject.getState().project?.id;
  if (!project) return;
  const what = choiceTitle(config.type, field);
  for (;;) {
    try {
      const list = await runTask(tr(`Looking for choices: ${what}…`, `正在查找可用的${what}…`), (taskId) => rpc('run.choices', { project, config: { ...config, id: '' } as RunConfig, field, taskId }));
      if (!list.length) throw new Error(tr('Nothing was found', '一个也没有找到'));
      return await choose<RunChoice>({
        title: tr(`${what} for “${config.name}”`, `“${config.name}”使用的${what}`),
        anchor,
        items: list.map((c) => ({ value: c, text: c.text, secondary: c.note ?? c.value, icon: c.value === now ? 'checked' : undefined })),
      });
    } catch (e) {
      const err = toRpcError(e);
      if (err.code === 'canceled') return;
      if (err.code === 'untrustedSdk' && err.details) {
        if (!(await confirmSdk(err.details as { kind: string; path: string }))) return;
      } else return void notifyError(tr(`Cannot List: ${what}`, `无法列出可用的${what}`), e);
    }
  }
}

/** 选好并记住，返回是否选了。 */
export async function askChoice(config: Omit<RunConfig, 'id'>, field: string, now?: string): Promise<boolean> {
  const c = await pickChoice(config, field, now);
  const project = useProject.getState().project?.id;
  if (!c || !project) return false;
  await rpc('run.choose', { project, config: { ...config, id: '' } as RunConfig, field, value: c.value, text: c.text });
  return true;
}
