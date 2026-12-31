/** 编辑运行配置与从其他工具导入的对话框。 */
import { useEffect, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import { rpc, toRpcError } from '@/api/client';
import type { FoundConfig, RunConfig, RunItem, RunStep, RunType, UnsupportedConfig } from '@/api/contract';
import { pickDirectory, pickFile } from '@/app/pickers';
import { joinPath } from '@/app/paths';
import { SdkSelect } from '@/features/sdk/SdkPage';
import { useSdkList } from '@/features/sdk/store';
import { tr } from '@/i18n';
import { openDialog } from '@/state/dialogs';
import type { DialogProps } from '@/state/dialogs';
import { notify, notifyError } from '@/state/notifications';
import { currentProject } from '@/state/project';
import { Banner, Button, Checkbox, ComboBox, Dialog, EmptyState, Icon, IconButton, Select, Splitter, TextArea, TextField, Toolbar, cx, messageBox, openMenuAt } from '@/ui';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import { envText, joinArgs, parseEnv, secretNames, splitArgs } from './args';
import { clean, isSet, problem, sections } from './fields';
import type { FieldDef } from './fields';
import { chooseConfig, reloadRuns, start, usedTypes, useRuns } from './store';
import { pickChoice } from './choices';
import { isKnown, runTypes, summary, typeIcon, typeTitle } from './text';
import './run.css';

interface Draft {
  /** 列表里的稳定编号；新建的还没有配置 id。 */
  key: string;
  config: RunConfig;
  shared: boolean;
  /** 打开时的内容，据此判断有没有改动；新建的为空。 */
  original: string;
}
const print = (c: RunConfig, shared: boolean) => JSON.stringify([clean(c), shared]);
const toDraft = ({ shared, ...config }: RunItem): Draft => ({ key: config.id, config: config as RunConfig, shared, original: print(config as RunConfig, shared) });
let seq = 0;

/** id 为要选中的配置；null 时新建，template 给出初始内容，缺省先让用户选类型。 */
export async function editConfig(id: string | null, template?: Partial<RunConfig>) {
  await reloadRuns();
  await openDialog(ConfigDialog, { id, template });
}

function unique(name: string, drafts: readonly Draft[]) {
  const taken = new Set(drafts.map((d) => d.config.name));
  if (!taken.has(name)) return name;
  for (let i = 2; ; i++) if (!taken.has(`${name} (${i})`)) return `${name} (${i})`;
}

interface Node extends TreeNodeLike<Node> {
  draft: Draft;
}

function ConfigDialog({ id, template, close }: DialogProps<void> & { id: string | null; template?: Partial<RunConfig> }) {
  const [drafts, setDrafts] = useState<Draft[]>(() => useRuns.getState().configs.map(toDraft));
  const [removed, setRemoved] = useState<Draft[]>([]);
  const [selected, setSelected] = useState<string | null>(id ?? null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ key: string; text: string } | null>(null);
  const [tree] = useState(() => new TreeState());

  const add = (config: Partial<RunConfig> & { type: RunType }, shared = false) => {
    const key = `new:${++seq}`;
    setDrafts((l) => [...l, { key, shared, original: '', config: { ...config, id: '', name: unique(config.name || typeTitle(config.type), l) } as RunConfig }]);
    setSelected(key);
  };
  // 带着模板打开时直接进入编辑。
  useEffect(() => {
    if (template?.type) add(template as RunConfig);
  }, []);
  useEffect(() => {
    if (selected && !tree.selected.has(selected)) tree.select([selected]);
  }, [selected, tree]);

  const current = drafts.find((d) => d.key === selected);
  const update = (f: (d: Draft) => Draft) => {
    setError(null);
    setDrafts((l) => l.map((d) => (d.key === selected ? f(d) : d)));
  };
  const roots = useMemo<Node[]>(() => drafts.map((draft) => ({ id: draft.key, draft })), [drafts]);
  const view = useMemo(() => ({ draft: d }: Node): NodeView => ({ icon: typeIcon(d.config.type), text: [{ text: d.config.name || tr('Unnamed', '未命名'), main: true, italic: !d.original }], right: d.shared ? <Icon name="folder" title={tr('Stored in the project', '存在项目中')} /> : undefined }), []);
  const chooseType = (at: Element) => openMenuAt(at, () => runTypes(usedTypes()).map((t) => ({ text: typeTitle(t), icon: typeIcon(t), run: () => add({ type: t }) })));

  const apply = async (): Promise<RunItem[] | null> => {
    const changed = drafts.filter((d) => print(d.config, d.shared) !== d.original);
    for (const d of changed) {
      const text = problem(d.config);
      if (text) {
        setSelected(d.key);
        setError({ key: d.key, text });
        return null;
      }
    }
    const project = currentProject().id;
    setBusy(true);
    try {
      for (const d of removed) if (d.config.id) await rpc('run.delete', { project, id: d.config.id });
      const out: RunItem[] = [];
      for (const d of changed) {
        try {
          out.push(await rpc('run.save', { project, config: clean(d.config), shared: d.shared }));
        } catch (e) {
          const err = toRpcError(e);
          setSelected(d.key);
          setError({ key: d.key, text: err.code === 'nameExists' ? tr('Another configuration already has this name', '已有同名的配置') : err.message });
          // 前面的已经存下，重新打开时不要再存一遍。
          await reloadRuns();
          return null;
        }
      }
      await reloadRuns();
      return out;
    } catch (e) {
      notifyError(tr('Cannot Save Run Configurations', '无法保存运行配置'), e);
      return null;
    } finally {
      setBusy(false);
    }
  };
  const ok = async (run: boolean) => {
    const name = current?.config.name.trim();
    if (!(await apply())) return;
    close();
    const item = useRuns.getState().configs.find((c) => c.name === name);
    if (item) chooseConfig(item);
    if (run && item) void start({ id: item.id });
  };

  return (
    <Dialog
      title={tr('Run Configurations', '运行配置')}
      width={920}
      height={640}
      minWidth={680}
      minHeight={420}
      sizeKey="run.configs"
      noPadding
      busy={busy}
      onOk={() => void ok(false)}
      extraButtons={[{ text: tr('Save and Run', '保存并运行'), disabled: !current, run: () => void ok(true) }]}
    >
      <Splitter
        direction="horizontal" unit="px" storageKey="run.editorList" defaultSize={230} minFirst={160} minSecond={380} divider="line" className="rce"
        first={
          <div className="run-side">
            <div className="rce-tools">
              <IconButton icon="add" text={tr('New Configuration', '新建配置')} onClick={(e) => chooseType(e.currentTarget)} />
              <Toolbar
                noOverflow
                label={tr('Run Configurations', '运行配置')}
                items={[
                  { icon: 'remove', text: tr('Delete', '删除'), disabled: !current, run: () => {
                    if (!current) return;
                    const i = drafts.indexOf(current);
                    const rest = drafts.filter((d) => d !== current);
                    if (current.original) setRemoved((r) => [...r, current]);
                    setDrafts(rest);
                    setSelected(rest[Math.min(i, rest.length - 1)]?.key ?? null);
                  } },
                  { icon: 'copy', text: tr('Duplicate', '复制一份'), disabled: !current, run: () => current && add(current.config, current.shared) },
                ]}
              />
            </div>
            <Tree<Node> roots={roots} state={tree} view={view} multi={false} showRootHandles={false} ariaLabel={tr('Run Configurations', '运行配置')} onSelectionChange={([n]) => n && setSelected(n.id)} empty={tr('No configurations yet', '还没有配置')} />
          </div>
        }
        second={
          current ? (
            <Form key={current.key} draft={current} others={drafts.filter((d) => d !== current).map((d) => d.config.name)} error={error?.key === current.key ? error.text : null} update={update} />
          ) : (
            <EmptyState style={{ height: '100%' }} lines={[tr('Create a configuration to describe how a program is started', '新建一个配置，说明程序怎样启动'), [{ link: tr('New configuration…', '新建配置…'), onClick: () => chooseType(document.querySelector('.rce-tools .iconbtn')!) }]]} />
          )
        }
      />
    </Dialog>
  );
}

function Form({ draft: d, others, error, update }: { draft: Draft; others: string[]; error: string | null; update: (f: (d: Draft) => Draft) => void }) {
  const c = d.config;
  const set = (key: string, v: unknown) => update((x) => ({ ...x, config: { ...x.config, [key]: v } }));
  const patch = (p: Partial<RunConfig>) => update((x) => ({ ...x, config: { ...x.config, ...p } }));
  const list = sections(c.type);
  const [more, setMore] = useState(() => list.some((s) => s.fields.some((f) => f.more && isSet(c, f))));
  const secrets = d.shared ? secretNames(c.env) : [];
  const known = isKnown(c.type);
  // 这个项目用不上、但已经选着的类型也要列出来。
  const types = [...new Set([...runTypes(usedTypes()), c.type])];
  return (
    <div className="rce-form">
      {error && <Banner type="error">{error}</Banner>}
      {!known && <Banner type="warning">{tr(`This version does not know the type “${c.type}”. Its settings are kept as they are and cannot be changed here.`, `这个版本不认识“${c.type}”类型。它的设置原样保留，在这里不能改。`)}</Banner>}
      <Row label={tr('Name:', '名称：')}>
        <TextField value={c.name} width="100%" autoFocus={!d.original} selectOnFocus onChange={(v) => set('name', v)} aria-label={tr('Name:', '名称：')} />
      </Row>
      <Row label={tr('Type:', '类型：')}>
        <Select value={c.type} disabled={!known} options={types.map((t) => ({ value: t, label: typeTitle(t) }))} onChange={(type) => set('type', type)} aria-label={tr('Type:', '类型：')} />
      </Row>
      {list.map((s, i) => {
        const shown = s.fields.filter((f) => !f.more || more || isSet(c, f));
        return (
          <section key={i}>
            {s.title && <div className="set-group-title"><span>{s.title}</span></div>}
            {shown.map((f) =>
              f.kind === 'check' ? (
                <Row key={f.key}>
                  <Checkbox checked={f.on ? c[f.key] !== false : !!c[f.key]} comment={f.comment} onChange={(v) => set(f.key, f.on ? (v ? undefined : false) : v || undefined)}>{f.label}</Checkbox>
                </Row>
              ) : (
                <Row key={f.key} label={f.label} comment={f.comment} top={f.kind === 'env' || f.kind === 'script' || f.kind === 'steps' || f.kind === 'configs'}>
                  <Control f={f} c={c} others={others} set={(v) => set(f.key, v)} patch={patch} />
                </Row>
              ),
            )}
          </section>
        );
      })}
      {!more && known && <Row><Button variant="link" onClick={() => setMore(true)}>{tr('More options', '更多选项')}</Button></Row>}
      <section>
        <div className="set-group-title"><span>{tr('Storage', '保存')}</span></div>
        <Row>
          <Checkbox checked={d.shared} onChange={(shared) => update((x) => ({ ...x, shared }))} comment={tr('Written to .peekide/launch.json so that it can be committed. Otherwise only this computer has it.', '写进 .peekide/launch.json，可以随项目提交；不勾选则只保存在这台电脑上。')}>
            {tr('Store in the project', '存到项目')}
          </Checkbox>
        </Row>
        {secrets.length > 0 && <Banner type="warning">{tr(`These variables look like secrets and would be visible to everyone with the project: ${secrets.join(', ')}. Put them in an ignored .env file instead.`, `这些变量看起来是密钥，存到项目后所有人都能看到：${secrets.join('、')}。建议改放到被 Git 忽略的 .env 文件里。`)}</Banner>}
        <Row label={tr('Folder:', '分组：')}>
          <TextField value={c.folder ?? ''} width={220} onChange={(v) => set('folder', v)} aria-label={tr('Folder:', '分组：')} placeholder={tr('None', '无')} />
        </Row>
      </section>
    </div>
  );
}

function Row({ label, comment, top, children }: { label?: string; comment?: string; top?: boolean; children: ReactNode }) {
  return (
    <div className={cx('rce-row', top && 'rce-top')}>
      <span className="rce-label">{label}</span>
      <div className="rce-control">
        {children}
        {comment && <div className="set-comment">{comment}</div>}
      </div>
    </div>
  );
}

/** 项目内的路径存成相对的，换一台机器也能用。 */
function relative(path: string): string {
  const base = joinPath(currentProject().path, '');
  const p = path.replace(/\\/g, '/');
  return p.toLowerCase().startsWith(base.replace(/\\/g, '/').toLowerCase()) ? p.slice(base.length) : path;
}

function Control({ f, c, others, set, patch }: { f: FieldDef; c: RunConfig; others: string[]; set: (v: unknown) => void; patch: (p: Partial<RunConfig>) => void }) {
  const { sdks } = useSdkList();
  const suggestions = useRuns((s) => s.suggestions) ?? [];
  const v = c[f.key];
  const label = f.label;
  switch (f.kind) {
    case 'select': return <Select value={(v as string) ?? ''} options={f.options!} onChange={(x) => set(x || undefined)} aria-label={label} />;
    case 'number': return <TextField value={v === undefined ? '' : String(v)} width={90} inputMode="numeric" placeholder={f.placeholder} aria-label={label} onChange={(x) => /^\d{0,5}$/.test(x) && set(x ? Math.min(65535, Number(x)) : undefined)} />;
    case 'args': return <ListField value={v} read={splitArgs} print={joinArgs} set={set} placeholder={f.placeholder} label={label} />;
    case 'words': return <ListField value={v} read={(s) => s.split(/[\s,，]+/).filter(Boolean)} print={(l) => (l ?? []).join(', ')} set={set} placeholder={f.placeholder} label={label} />;
    case 'script': return <TextArea value={(v as string) ?? ''} onChange={set} mono rows={5} className="rce-wide" aria-label={label} />;
    case 'env': return <EnvField value={v as Record<string, string>} set={set} placeholder={f.placeholder} label={label} />;
    case 'sdk': return <SdkSelect kind={f.sdk!} value={(v as string) ?? ''} sdks={sdks} onChange={(x) => set(x || undefined)} />;
    case 'choice': {
      const pick = async (at: Element) => {
        const x = await pickChoice(c, f.key, v as string, at);
        if (x) set(x.value);
      };
      return <TextField value={(v as string) ?? ''} width="100%" mono placeholder={f.placeholder ?? tr('Ask when starting, then remember', '启动时问一次，然后记住')} aria-label={label} onChange={(x) => set(x || undefined)} suffix={<IconButton size="inline" icon="chevronDown" text={tr('Choose…', '选择…')} onClick={(e) => void pick(e.currentTarget)} />} />;
    }
    case 'mainClass':
      return (
        <ComboBox
          value={(v as string) ?? ''} width="100%" mono placeholder={f.placeholder} aria-label={label} onChange={set}
          options={suggestions.filter((s) => s.type === 'java').map((s) => ({ value: s.mainClass as string, trailing: s.module as string }))}
          onPick={(x) => {
            const s = suggestions.find((y) => y.type === 'java' && y.mainClass === x);
            if (s) patch({ mainClass: x, module: s.module, ...(s.port && !c.port ? { port: s.port } : null) });
          }}
        />
      );
    case 'npmScript':
      return (
        <ComboBox
          value={(v as string) ?? ''} width="100%" mono aria-label={label} onChange={set} disabled={!!c.command && c.command !== 'run'}
          options={suggestions.filter((s) => s.type === 'npm').map((s) => ({ value: s.script as string, trailing: s.cwd }))}
        />
      );
    case 'module': return <ModuleField value={(v as string) ?? ''} set={set} label={label} />;
    case 'file':
    case 'dir': {
      const pick = async () => {
        const o = { title: label.replace(/[:：]$/, ''), defaultPath: currentProject().path };
        const p = await (f.kind === 'dir' ? pickDirectory(o) : pickFile(o));
        if (p) set(relative(p));
      };
      return <TextField value={(v as string) ?? ''} width="100%" mono placeholder={f.placeholder} aria-label={label} onChange={set} suffix={<IconButton size="inline" icon="inlineBrowse" text={tr('Browse…', '浏览…')} onClick={() => void pick()} />} />;
    }
    case 'configs': return <ConfigList value={(v as string[]) ?? []} others={others} set={set} />;
    case 'steps': return <Steps value={(v as RunStep[]) ?? []} others={others} set={set} />;
    default: return <TextField value={(v as string) ?? ''} width="100%" mono placeholder={f.placeholder} aria-label={label} onChange={set} />;
  }
}

/** 编辑时保留用户原样的输入，否则刚敲下的空格会被整理掉。 */
function ListField({ value, read, print: show, set, placeholder, label }: { value: unknown; read: (s: string) => string[]; print: (l?: string[]) => string; set: (v: unknown) => void; placeholder?: string; label: string }) {
  const [text, setText] = useState(() => show(value as string[]));
  return <TextField value={text} width="100%" mono placeholder={placeholder} aria-label={label} onChange={(t) => (setText(t), set(read(t)))} />;
}

function EnvField({ value, set, placeholder, label }: { value?: Record<string, string>; set: (v: unknown) => void; placeholder?: string; label: string }) {
  const [text, setText] = useState(() => envText(value));
  return <TextArea value={text} mono rows={3} className="rce-wide" placeholder={placeholder} aria-label={label} onChange={(t) => (setText(t), set(parseEnv(t)))} />;
}

function ModuleField({ value, set, label }: { value: string; set: (v: unknown) => void; label: string }) {
  const [list, setList] = useState<string[]>([]);
  useEffect(() => void rpc('run.modules', { project: currentProject().id }).then(setList, () => {}), []);
  const options = [{ value: '', label: tr('Find by main class', '按主类查找') }, ...[...new Set([...list, ...(value ? [value] : [])])].map((m) => ({ value: m, label: m === '.' ? currentProject().name : m }))];
  return <Select value={value} options={options} onChange={(x) => set(x || undefined)} aria-label={label} />;
}

function ConfigList({ value, others, set }: { value: string[]; others: string[]; set: (v: unknown) => void }) {
  const names = [...value, ...others.filter((n) => !value.includes(n))];
  if (!names.length) return <span className="secondary">{tr('Create other configurations first', '请先创建其他配置')}</span>;
  return (
    <div className="rce-list">
      {names.map((n) => (
        <Checkbox key={n} checked={value.includes(n)} onChange={(on) => set(on ? [...value, n] : value.filter((x) => x !== n))}>{others.includes(n) ? n : tr(`${n} (does not exist)`, `${n}（不存在）`)}</Checkbox>
      ))}
    </div>
  );
}

function Steps({ value, others, set }: { value: RunStep[]; others: string[]; set: (v: unknown) => void }) {
  const change = (i: number, s: RunStep | null) => set(s ? value.map((x, k) => (k === i ? s : x)) : value.filter((_, k) => k !== i));
  return (
    <div className="rce-steps">
      {value.map((s, i) => (
        <div key={i} className="rce-step">
          {'config' in s ? (
            <Select value={s.config} options={[...new Set([...others, s.config])].map((n) => ({ value: n, label: tr(`Run “${n}”`, `运行“${n}”`) }))} onChange={(config) => change(i, { config })} aria-label={tr('Configuration', '配置')} />
          ) : (
            <TextField value={s.command} width="100%" mono placeholder={tr('Command', '命令')} aria-label={tr('Command', '命令')} onChange={(command) => change(i, { command })} />
          )}
          <IconButton icon="closeSmall" text={tr('Remove', '移除')} onClick={() => change(i, null)} />
        </div>
      ))}
      <div className="rce-step">
        <Button variant="link" disabled={!others.length} onClick={() => set([...value, { config: others[0] }])}>{tr('+ Another configuration', '+ 另一个配置')}</Button>
        <Button variant="link" onClick={() => set([...value, { command: '' }])}>{tr('+ Command', '+ 命令')}</Button>
      </div>
    </div>
  );
}

// ── 导入 ──


export async function importConfigs() {
  try {
    const r = await rpc('run.import', { project: currentProject().id });
    if (!('items' in r)) return;
    if (!r.items.length && !r.unsupported.length) {
      await messageBox({ title: tr('Import Run Configurations', '导入运行配置'), type: 'info', message: tr('Nothing was found in this project. Supported: .idea and .run folders, .claude/launch.json and .vscode/launch.json.', '项目里没有找到可以导入的配置。支持 .idea 与 .run 目录、.claude/launch.json、.vscode/launch.json。') });
      return;
    }
    const names = await openDialog(ImportDialog, { items: r.items, unsupported: r.unsupported });
    if (!names?.length) return;
    const done = await rpc('run.import', { project: currentProject().id, names });
    await reloadRuns();
    if ('added' in done) notify({ content: tr(`Imported ${done.added} run configurations`, `已导入 ${done.added} 个运行配置`) });
  } catch (e) {
    notifyError(tr('Import Failed', '导入失败'), e);
  }
}

function ImportDialog({ items, unsupported, close }: DialogProps<string[]> & { items: FoundConfig[]; unsupported: UnsupportedConfig[] }) {
  const exists = useRuns((s) => s.configs).map((c) => c.name);
  const [on, setOn] = useState(() => new Set(items.filter((i) => !exists.includes(i.name) && !i.temporary).map((i) => i.name)));
  const toggle = (n: string, v: boolean) => {
    const next = new Set(on);
    if (v) next.add(n);
    else next.delete(n);
    setOn(next);
  };
  return (
    <Dialog title={tr('Import Run Configurations', '导入运行配置')} width={620} okText={tr('Import', '导入')} okDisabled={!on.size} onOk={() => close([...on])}>
      <div className="rce-import">
        {items.map((i) => {
          const dup = exists.includes(i.name);
          return (
            <Checkbox key={i.name} checked={on.has(i.name)} disabled={dup} onChange={(v) => toggle(i.name, v)}>
              <span className="rce-found"><Icon name={typeIcon(i.type)} /> {i.name} <span className="secondary ellipsis">{dup ? tr('already exists', '已存在') : [i.temporary && tr('temporary', '临时'), summary(i), i.source].filter(Boolean).join(' · ')}</span></span>
              {i.lost?.map((l) => <span key={l.name} className="rce-lost">{l.what === 'sdk' ? tr(`“${l.name}” was not found. The SDK of the project is used`, `没有找到“${l.name}”，改用项目的 SDK`) : tr(`Task before launch left out: ${l.name}`, `启动前任务没有带过来：${l.name}`)}</span>)}
            </Checkbox>
          );
        })}
        {unsupported.length > 0 && (
          <>
            <div className="set-group-title"><span>{tr('Not supported', '不支持的类型')}</span></div>
            {unsupported.map((u) => <div key={`${u.source}:${u.name}`} className="secondary">{u.name} · {u.kind} · {u.source}</div>)}
          </>
        )}
      </div>
    </Dialog>
  );
}

