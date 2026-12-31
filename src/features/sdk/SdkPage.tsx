/** 设置页“SDK”：本机装了哪些，这个项目用哪个。改动立即生效，不经过“应用”。 */
import { useEffect, useMemo, useState } from 'react';
import { rpc } from '@/api/client';
import type { MavenFiles, ResolvedSdk, Sdk, SdkKind } from '@/api/contract';
import { revealText } from '@/app/fileManager';
import { pickDirectory, pickFile } from '@/app/pickers';
import { without } from '@/host';
import { tr } from '@/i18n';
import { notifyError } from '@/state/notifications';
import { declaredSdk } from '@/state/extensions';
import { useProject } from '@/state/project';
import { Banner, Icon, IconButton, Select, Spinner, TextField, Toolbar, messageBox, tip } from '@/ui';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import { homeText, kindIcon, kindTitle, missingText, originText, sdkKinds, sdkName, specFor } from './model';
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
    () => sdkKinds().map((kind) => ({ id: kind, kind, children: sdks.filter((s) => s.kind === kind).map((sdk) => ({ id: sdk.id, kind, sdk })) })).filter((n) => n.children.length),
    [sdks],
  );
  const sdk = selected?.sdk && sdks.find((s) => s.id === selected.sdk!.id);
  const isDefault = !!sdk && defaults[sdk.kind] === sdk.id;

  const add = async () => {
    const path = await pickDirectory({ outside: true, title: tr('Select SDK Home', '选择 SDK 安装目录'), message: tr(`Installation folder. Supported: ${sdkKinds().map(kindTitle).join(', ')}`, `安装目录，支持 ${sdkKinds().map(kindTitle).join('、')}`) });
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
        if (!n.sdk) return { icon: kindIcon(n.kind), text: [{ text: kindTitle(n.kind), bold: true, main: true }, { text: `  ${n.children!.length}`, gray: true }] };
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
          !without('desktop') && { icon: 'open', text: revealText(), disabled: !sdk, run: () => sdk && guard(failed, () => rpc('app.revealInFileManager', { path: sdk.home })) },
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
          {resolved.filter((r) => r.sdk || r.spec || declaredSdk(r.kind)).map((r) => (
            <ProjectRow key={r.kind} r={r} choice={choices[r.kind]} sdks={sdks} onChange={(spec) => guard(failed, () => rpc('sdk.setProject', { project: project.id, kind: r.kind, spec }))} />
          ))}
          {resolved.some((r) => r.kind === 'maven' && r.sdk) && <MavenFilesRows key={project.id} project={project.id} />}
        </section>
      )}
    </div>
  );
}

/** Maven 的 settings 文件与本地仓库：只对这个项目生效，运行配置里另外写了的以配置为准。 */
function MavenFilesRows({ project }: { project: string }) {
  const [files, setFiles] = useState<MavenFiles | null>(null);
  useEffect(() => void rpc('maven.files', { project }).then(setFiles, () => {}), [project]);
  if (!files) return null;
  const save = (f: MavenFiles) => {
    setFiles(f);
    guard(tr('Cannot Save', '无法保存'), () => rpc('maven.setFiles', { project, files: f }));
  };
  const row = (key: keyof MavenFiles, label: string, usual: string, pick: () => Promise<string | undefined>) => (
    <div className="sdk-row sdk-maven">
      <span className="sdk-kind">{label}</span>
      <TextField value={files[key] ?? ''} placeholder={usual} mono width="100%" aria-label={label} onChange={(v) => setFiles({ ...files, [key]: v })} onBlur={() => save(files)} />
      <IconButton icon="open" text={tr('Browse…', '浏览…')} onClick={() => void pick().then((p) => p && save({ ...files, [key]: p }))} />
    </div>
  );
  return (
    <>
      {row('settings', tr('Maven settings', 'Maven 设置'), '~/.m2/settings.xml', () => pickFile({ outside: true, title: tr('Select settings.xml', '选择 settings.xml'), filters: [{ name: 'XML', extensions: ['xml'] }] }))}
      {row('localRepository', tr('Local repository', '本地仓库'), '~/.m2/repository', () => pickDirectory({ outside: true, title: tr('Select the Local Repository', '选择本地仓库目录') }))}
    </>
  );
}

const AUTO = '';

function ProjectRow({ r, choice, sdks, onChange }: { r: ResolvedSdk; choice?: string; sdks: Sdk[]; onChange: (spec: string | null) => void }) {
  return (
    <div className="sdk-row">
      <span className="sdk-kind"><Icon name={kindIcon(r.kind)} /> {kindTitle(r.kind)}</span>
      <SdkSelect kind={r.kind} value={choice ?? AUTO} sdks={sdks} onChange={(v) => onChange(v || null)} />
      <span className={r.sdk ? 'secondary ellipsis' : 'set-error ellipsis'} {...tip(r.sdk?.home ?? '')}>
        {r.sdk ? [r.sdk.version, originText(r)].filter(Boolean).join(' · ') : `${missingText(r)} · ${originText(r)}`}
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
