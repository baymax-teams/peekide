/** 这次运行用的是哪份 SDK、为什么是它，以及当场换一份。 */
import type { ResolvedSdk, RunSession, SdkKind } from '@/api/contract';
import { rpc } from '@/api/client';
import { kindTitle, homeText, originText, sdkName, shortVersion, specFor } from '@/features/sdk/model';
import { tr } from '@/i18n';
import { services } from '@/services';
import { declaredRun } from '@/state/extensions';
import { notify, notifyError } from '@/state/notifications';
import { useProject } from '@/state/project';
import { getSettings, setUiState } from '@/state/settings';
import { ActionLink, choose, tip } from '@/ui';
import { askChoice, choiceTitle } from './choices';
import { editConfig } from './editor';
import { isLive, restart, useRuns } from './store';

const KIND: Record<string, SdkKind> = { java: 'java', jar: 'java', maven: 'java', gradle: 'java', npm: 'node', node: 'node', python: 'python', go: 'go', cargo: 'rust' };
const kindOf = (type: string) => KIND[type] ?? declaredRun(type)?.fields.find((f) => f.kind === 'sdk')?.sdk;

/** 与程序语言对应的那一份；Maven 之类只是工具，不显示。 */
export const mainSdk = (s: RunSession): ResolvedSdk | undefined => s.sdks?.find((r) => r.kind === kindOf(s.config.type) && r.sdk);

/** 为项目选一份；选完重新运行才生效。 */
export async function chooseSdk(kind: SdkKind, session?: RunSession) {
  const project = useProject.getState().project;
  if (!project) return;
  const title = kindTitle(kind);
  try {
    const { sdks } = await rpc('sdk.list', {});
    const list = sdks.filter((s) => s.kind === kind);
    const now = session && mainSdk(session)?.sdk?.id;
    const picked = await choose<string>({
      title: tr(`${title} for “${project.name}”`, `“${project.name}”使用的 ${title}`),
      items: [
        { value: '', text: tr('Automatic', '自动选择'), secondary: tr('by project files, then the default', '先看项目文件，再用默认的') },
        ...list.map((s) => ({ value: specFor(s, list), text: sdkName(s), secondary: homeText(s), icon: s.id === now ? 'checked' : undefined })),
        { value: '*', text: tr('SDK Settings…', 'SDK 设置…') },
      ],
    });
    if (picked === undefined) return;
    if (picked === '*') return services.openSettings('sdk');
    await rpc('sdk.setProject', { project: project.id, kind, spec: picked || null });
    const s = session && useRuns.getState().sessions.find((x) => x.id === session.id);
    if (s && isLive(s)) usedNext(s, title);
  } catch (e) {
    notifyError(tr('Cannot Update SDKs', '无法更新 SDK'), e);
  }
}

const usedNext = (s: RunSession, title: string) => notify({ key: 'run.sdk', content: tr(`The new ${title} is used from the next start`, `新选的${/^[\w.]/.test(title) ? ` ${title} ` : title}从下次启动起生效`), actions: [{ text: tr('Rerun', '重新运行'), run: () => void restart(s) }] });

/** 这次运行临时选的，例如哪台设备；点一下换一个。 */
export function ChoiceChips({ session: s }: { session: RunSession }) {
  const change = async (field: string, now: string) => {
    try {
      if ((await askChoice(s.config, field, now)) && isLive(s)) usedNext(s, choiceTitle(s.config.type, field));
    } catch (e) {
      notifyError(tr('Cannot Save', '无法保存'), e);
    }
  };
  return s.choices?.map((c) => (
    <span key={c.field} className="run-choice ellipsis" {...tip(`${choiceTitle(s.config.type, c.field)}: ${c.value}`)}>
      <ActionLink onClick={() => void change(c.field, c.value)}>{c.text}</ActionLink>
    </span>
  ));
}

export function SdkChip({ session: s }: { session: RunSession }) {
  const r = mainSdk(s);
  if (!r?.sdk) return null;
  const text = `${kindTitle(r.kind)} ${shortVersion(r.sdk)}`;
  return (
    <span className="run-sdk" {...tip(`${sdkName(r.sdk)}\n${homeText(r.sdk)}\n${originText(r)}`)}>
      <ActionLink onClick={() => void (r.origin === 'config' && useRuns.getState().configs.some((c) => c.id === s.configId) ? editConfig(s.configId) : chooseSdk(r.kind, s))}>{text}</ActionLink>
    </span>
  );
}

const HINT = 'run.jdkHint:';

/** 项目没有指定 JDK，本机又有几个大版本时，说明替它选了哪一个。每个项目只说一次。 */
export async function hintJdk(s: RunSession) {
  const r = mainSdk(s);
  const project = useProject.getState().project;
  if (r?.kind !== 'java' || !r.sdk || !['newest', 'environment'].includes(r.origin) || !project) return;
  const key = HINT + project.path;
  if (getSettings().ui[key]) return;
  setUiState(key, true);
  const { sdks } = await rpc('sdk.list', {});
  if (new Set(sdks.filter((x) => x.kind === 'java').map(shortVersion)).size < 2) return;
  notify({
    key: 'run.jdkHint',
    title: tr(`Using JDK ${shortVersion(r.sdk)}`, `正在使用 JDK ${shortVersion(r.sdk)}`),
    content: tr(`“${project.name}” does not say which JDK it needs, so this one was picked (${originText(r)}). If it fails to compile or start, choose another.`, `“${project.name}”没有写明需要哪个 JDK，因此选了这个（${originText(r)}）。编译或启动不正常时，可以换一个。`),
    actions: [{ text: tr('Choose JDK…', '选择 JDK…'), run: () => void chooseSdk('java', s) }],
  });
}
