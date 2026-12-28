/** 设置页“SDK”：本机装了哪些，这个项目用哪个。改动立即生效，不经过“应用”。 */
import { useMemo, useState } from 'react';
import { rpc } from '@/api/client';
import type { ResolvedSdk, Sdk, SdkKind } from '@/api/contract';
import { pickDirectory } from '@/app/pickers';
import { without } from '@/host';
import { tr } from '@/i18n';
import { isMac } from '@/platform';
import { notifyError } from '@/state/notifications';
import { useProject } from '@/state/project';
import { Banner, Icon, Select, Spinner, Toolbar, fileIcon, messageBox, tip } from '@/ui';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import { KIND_FILE, SDK_KINDS, homeText, kindTitle, missingText, originText, sdkName, specFor } from './model';
import { rescanSdks, useSdkList } from './store';
import './sdk.css';

interface Node extends TreeNodeLike<Node> {
  kind: SdkKind;
  sdk?: Sdk;
}

const guard = (title: string, f: () => Promise<unknown>) => void f().catch((e) => notifyError(title, e));

export function SdkPage() {
  const { sdks, defaults, loaded, busy, error, resolved, choices } = useSdkList();
  const project = useProject((s) => s.project);
  const [state] = useState(() => new TreeState());
  const [selected, setSelected] = useState<Node | null>(null);
  const roots = useMemo<Node[]>(
    () => SDK_KINDS.map((kind) => ({ id: kind, kind, children: sdks.filter((s) => s.kind === kind).map((sdk) => ({ id: sdk.id, kind, sdk })) })).filter((n) => n.children.length),
    [sdks],
  );
  const sdk = selected?.sdk && sdks.find((s) => s.id === selected.sdk!.id);
  const isDefault = !!sdk && defaults[sdk.kind] === sdk.id;

  const add = async () => {
    const path = await pickDirectory({ outside: true, title: tr('Select SDK Home', '选择 SDK 安装目录'), message: tr('Installation folder of a JDK, Maven, Gradle, Node.js, Python or Go:', 'JDK、Maven、Gradle、Node.js、Python 或 Go 的安装目录：') });
    if (!path) return;
    const s = await rpc('sdk.add', { path });
    state.setExpanded([s.kind], true);
    state.select([s.id]);
  };
  const importIdea = async () => {
    const { added } = await rpc('sdk.importIdea', {});
    await messageBox({ title: tr('Import from Another IDE', '从其他 IDE 导入'), message: added ? tr(`Added ${added} SDKs`, `已添加 ${added} 个 SDK`) : tr('No other SDKs were found in the settings of other IDEs on this computer', '本机其他 IDE 的设置里没有找到新的 SDK'), type: 'info' });
  };
  const failed = tr('Cannot Update SDKs', '无法更新 SDK');

  const view = useMemo(
    () =>
      (n: Node): NodeView => {
        if (!n.sdk) return { icon: fileIcon(KIND_FILE[n.kind]), text: [{ text: kindTitle(n.kind), bold: true, main: true }, { text: `  ${n.children!.length}`, gray: true }] };
        const on = defaults[n.kind] === n.sdk.id;
        return { text: [{ text: sdkName(n.sdk), main: true }, ...(on ? [{ text: `  ${tr('default', '默认')}`, color: 'var(--link)' }] : []), { text: `  ${homeText(n.sdk)}`, gray: true }], tooltip: n.sdk.home };
      },
    [defaults],
  );

  return (
    <div className="sdk-page">
      {error && <Banner type="error">{error}</Banner>}
      <Toolbar
        label="SDK"
        items={[
          { icon: 'add', text: tr('Add SDK…', '添加 SDK…'), run: () => guard(failed, add) },
          { icon: 'remove', text: tr('Remove from List', '从列表移除'), disabled: !sdk, run: () => sdk && guard(failed, () => rpc('sdk.remove', { id: sdk.id })) },
          { icon: 'favorite', text: isDefault ? tr('Clear Default', '取消默认') : tr('Use by Default', '设为默认'), disabled: !sdk, run: () => sdk && guard(failed, () => rpc('sdk.setDefault', { kind: sdk.kind, id: isDefault ? null : sdk.id })) },
          !without('desktop') && { icon: 'open', text: isMac ? tr('Reveal in Finder', '在访达中显示') : tr('Show in Explorer', '在资源管理器中显示'), disabled: !sdk, run: () => sdk && guard(failed, () => rpc('app.revealInFileManager', { path: sdk.home })) },
          '-',
          { icon: 'refresh', text: tr('Scan Again', '重新扫描'), disabled: busy, run: () => void rescanSdks() },
          !without('desktop') && { icon: 'import', text: tr('Import from Another IDE', '从其他 IDE 导入'), run: () => guard(failed, importIdea) },
        ]}
      />
      <div className="sdk-list">
        {!loaded && busy ? (
          <div className="sdk-loading"><Spinner /> {tr('Looking for installed SDKs…', '正在查找已安装的 SDK…')}</div>
        ) : (
          <Tree<Node> roots={roots} state={state} view={view} defaultExpanded multi={false} ariaLabel="SDK" onSelectionChange={([n]) => setSelected(n ?? null)} empty={tr('No SDKs found', '没有找到 SDK')} />
        )}
      </div>
      {project && (
        <section className="sdk-project" aria-label={tr('Used by This Project', '此项目使用')}>
          <div className="set-group-title"><span>{tr(`Used by “${project.name}”`, `“${project.name}”使用`)}</span></div>
          {resolved.filter((r) => r.sdk || r.spec).map((r) => (
            <ProjectRow key={r.kind} r={r} choice={choices[r.kind]} sdks={sdks} onChange={(spec) => guard(failed, () => rpc('sdk.setProject', { project: project.id, kind: r.kind, spec }))} />
          ))}
        </section>
      )}
    </div>
  );
}

const AUTO = '';

function ProjectRow({ r, choice, sdks, onChange }: { r: ResolvedSdk; choice?: string; sdks: Sdk[]; onChange: (spec: string | null) => void }) {
  return (
    <div className="sdk-row">
      <span className="sdk-kind"><Icon name={fileIcon(KIND_FILE[r.kind])} /> {kindTitle(r.kind)}</span>
      <SdkSelect kind={r.kind} value={choice ?? AUTO} sdks={sdks} onChange={(v) => onChange(v || null)} />
      <span className={r.sdk ? 'secondary ellipsis' : 'set-error ellipsis'} {...tip(r.sdk?.home ?? '')}>
        {r.sdk ? `${r.sdk.version} · ${originText(r)}` : `${missingText(r)} · ${originText(r)}`}
      </span>
    </div>
  );
}

/** 版本选择框；第一项为自动。值是版本要求，见 specFor。 */
export function SdkSelect({ kind, value, sdks, onChange, id }: { kind: SdkKind; value: string; sdks: readonly Sdk[]; onChange: (spec: string) => void; id?: string }) {
  const list = sdks.filter((s) => s.kind === kind);
  const options = [{ value: AUTO, label: tr('Automatic', '自动') }, ...list.map((s) => ({ value: specFor(s, list), label: `${sdkName(s)}${specFor(s, list) === s.home ? `  ${homeText(s)}` : ''}` }))];
  // 记录的版本本机没有时也要显示出来，不能悄悄变成别的。
  if (!options.some((o) => o.value === value)) options.push({ value, label: tr(`${value} (not installed)`, `${value}（未安装）`) });
  return <Select id={id} value={value} options={options} onChange={onChange} aria-label={kindTitle(kind)} />;
}
