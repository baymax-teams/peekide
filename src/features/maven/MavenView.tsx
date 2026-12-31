/** “Maven”工具窗口：模块、生命周期、插件、Profile 与依赖。 */
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { create } from 'zustand';
import { on, rpc } from '@/api/client';
import type { MavenDependency, MavenModule, MavenOptions } from '@/api/contract';
import { joinPath } from '@/app/paths';
import { splitArgs } from '@/features/run/args';
import { editConfig } from '@/features/run/editor';
import { start } from '@/features/run/store';
import { tr } from '@/i18n';
import { services } from '@/services';
import { languageOn } from '@/state/languages';
import { notifyError } from '@/state/notifications';
import { keepPerProject, useProject } from '@/state/project';
import { getSettings, setUiState } from '@/state/settings';
import { runTask } from '@/state/tasks';
import { registerToolWindow } from '@/state/toolWindows';
import { Button, Checkbox, Dialog, EmptyState, fileIcon, SearchField, Spinner, Toolbar, openMenuAt, prompt } from '@/ui';
import type { MenuEntry } from '@/ui';
import { openDialog } from '@/state/dialogs';
import { settled } from '@/state/settled';
import { Tree, TreeState } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import { PHASES, asXml, configOf, coordinates, countConflicts, filterTree, goalsOf, updateConfig } from './model';
import './maven.css';

interface State {
  project: string | null;
  modules: MavenModule[];
  profiles: string[];
  options: MavenOptions;
}
const DEFAULTS: MavenOptions = { profiles: [], skipTests: false, offline: false, alsoMake: true };
export const useMaven = create<State>(() => ({ project: null, modules: [], profiles: [], options: DEFAULTS }));

/** 项目里有 pom.xml 时窗口才出现。 */
const register = () =>
  registerToolWindow({
    id: 'maven', title: () => 'Maven', icon: 'twMaven_20', edge: 'right', order: 10, component: MavenView, detachable: {},
    available: (p) => useMaven.getState().project === p.id && useMaven.getState().modules.length > 0 && languageOn('java'),
  });

/** 0.7.3 及以前存在界面状态里，后端看不到；第一次读到时搬过去。页面由别的程序提供时，它可能不许用这个命令。 */
async function readOptions(project: string): Promise<MavenOptions> {
  const saved = await rpc('maven.options', { project });
  if (saved) return saved;
  const key = `maven.options:${useProject.getState().project?.path}`;
  const old = getSettings().ui[key] as Partial<MavenOptions> | undefined;
  if (!old) return DEFAULTS;
  const options = { ...DEFAULTS, ...old };
  await rpc('maven.setOptions', { project, options });
  setUiState(key, undefined);
  return options;
}

/** 依次写：连着勾两下，后一次不能先到。 */
let writing: Promise<unknown> = Promise.resolve();
function setOptions(options: MavenOptions) {
  const { project } = useMaven.getState();
  if (!project) return;
  useMaven.setState({ options });
  writing = writing.then(() => rpc('maven.setOptions', { project, options })).catch((e) => void notifyError('Maven', e));
}

async function load() {
  const project = useProject.getState().project?.id;
  if (!project) return;
  const before = useMaven.getState();
  const had = before.project === project && before.modules.length > 0;
  try {
    const [r, options] = await Promise.all([rpc('maven.projects', { project }), readOptions(project).catch((e) => (console.error(e), DEFAULTS))]);
    if (useProject.getState().project?.id !== project) return;
    // 读的时候又勾了别的，以勾的为准。
    const now = useMaven.getState();
    useMaven.setState({ project, ...r, options: now.project === project && now.options !== before.options ? now.options : options });
    if (r.modules.length > 0 !== had) register();
  } catch (e) {
    console.error(e);
  }
}

export function initMaven() {
  register();
  keepPerProject<State>({
    take: () => useMaven.getState(),
    // 有没有这个窗口由内容决定，要重新登记一次。
    put: (kept) => (useMaven.setState(kept), register()),
  });
  let last: string | undefined;
  const follow = () => {
    const id = useProject.getState().project?.id;
    if (id === last) return;
    last = id;
    void load();
  };
  useProject.subscribe(follow);
  follow();
  const later = settled(load, 1500, 5000);
  on('repo.changed', (e) => e.project === useProject.getState().project?.id && e.kinds.includes('worktree') && later());
  on('files.changed', (e) => e.project === useProject.getState().project?.id && later());
}

interface Node extends TreeNodeLike<Node> {
  kind: 'module' | 'group' | 'goal' | 'profile';
  title: string;
  module?: MavenModule;
  goal?: string;
}


export function MavenView() {
  const { modules, profiles: own, options: o } = useMaven();
  const [state] = useState(() => new TreeState());
  const [picked, setPicked] = useState<Node[]>([]);
  const latest = useRef(o);
  latest.current = o;

  const profiles = useMemo(() => [...new Set([...modules.flatMap((m) => m.profiles), ...own])].sort(), [modules, own]);
  const roots = useMemo(() => {
    const node = (m: MavenModule): Node => {
      const goals = (list: string[], base: string): Node[] => list.map((g) => ({ id: `${base}/${g}`, kind: 'goal', title: g, goal: g, module: m }));
      const id = `m:${m.dir}`;
      const plugins = m.plugins.filter((p) => goalsOf(p).length);
      return {
        id, kind: 'module', title: m.artifactId || m.dir, module: m,
        children: [
          { id: `${id}/life`, kind: 'group', title: tr('Lifecycle', '生命周期'), module: m, children: goals(PHASES, `${id}/life`) },
          ...(plugins.length ? [{ id: `${id}/plugins`, kind: 'group' as const, title: tr('Plugins', '插件'), module: m, children: plugins.map((p): Node => ({ id: `${id}/plugins/${p}`, kind: 'group', title: p, module: m, children: goals(goalsOf(p), `${id}/plugins/${p}`) })) }] : []),
          ...modules.filter((x) => x.parent === m.dir && x !== m).map(node),
        ],
      };
    };
    const tops = modules.filter((m) => m.parent === undefined).map(node);
    if (!profiles.length) return tops;
    return [{ id: 'profiles', kind: 'group', title: 'Profiles', children: profiles.map((p): Node => ({ id: `p:${p}`, kind: 'profile', title: p })) } satisfies Node, ...tops];
  }, [modules, profiles]);

  const toggle = (p: string) => setOptions({ ...o, profiles: o.profiles.includes(p) ? o.profiles.filter((x) => x !== p) : [...o.profiles, p] });
  const run = (m: MavenModule, goals: string[]) => void start({ config: configOf(useMaven.getState().modules, m, goals, latest.current) });
  const view = useCallback(
    (n: Node): NodeView => {
      if (n.kind === 'profile') return { icon: undefined, check: { state: o.profiles.includes(n.title) ? 'on' : 'off' }, text: [{ text: n.title, main: true }] };
      const m = n.module;
      if (n.kind === 'module') return { icon: 'twMaven_20', text: [{ text: n.title, main: true }, { text: `  ${m!.version}`, gray: true }], tooltip: `${m!.groupId}:${m!.artifactId}:${m!.version}\n${m!.dir || '.'}` };
      if (n.kind === 'group') return { icon: 'folder', text: [{ text: n.title, main: true }] };
      const off = n.goal === 'test' && o.skipTests;
      return { icon: 'settings', text: [{ text: n.title, main: true, gray: off }], actions: [{ id: 'run', title: tr('Run', '运行'), icon: 'run', onClick: () => run(m!, [n.goal!]) }] };
    },
    [o.profiles.join(), o.skipTests],
  );
  const update = (m: MavenModule) => void start({ config: updateConfig(useMaven.getState().modules, m, latest.current, tr('update dependencies', '更新依赖')) });
  const goals = picked.filter((n) => n.kind === 'goal');
  // 同一个模块里选了几个，合成一条命令，按生命周期的先后。
  const runPicked = () => {
    const by = new Map<MavenModule, string[]>();
    for (const n of goals) by.set(n.module!, [...(by.get(n.module!) ?? []), n.goal!]);
    const order = (g: string) => (PHASES.includes(g) ? PHASES.indexOf(g) : PHASES.length);
    for (const [m, l] of by) run(m, l.sort((a, b) => order(a) - order(b)));
  };
  const current = picked[picked.length - 1]?.module ?? modules.find((m) => m.parent === undefined);
  const ask = async (m: MavenModule) => {
    const text = await prompt({ title: tr('Execute Maven Goal', '执行 Maven 目标'), message: tr(`Goals and options for “${m.artifactId}”:`, `在“${m.artifactId}”中执行：`), placeholder: 'clean package -Dkey=value', mono: true, width: 460 });
    if (text) run(m, splitArgs(text));
  };
  const menu = (n: Node): MenuEntry[] => {
    const m = n.module;
    if (!m) return n.kind === 'profile' ? [{ text: tr('Activate', '激活'), checked: o.profiles.includes(n.title), run: () => toggle(n.title) }] : [];
    const root = useProject.getState().project!.path;
    return [
      goals.length > 0 && n.kind === 'goal' && { text: tr('Run', '运行'), icon: 'run', run: runPicked },
      n.kind === 'goal' && { text: tr('Save as Configuration…', '保存为配置…'), icon: 'save', run: () => editConfig(null, { ...configOf(modules, m, goals.length ? goals.map((x) => x.goal!) : [n.goal!], o), id: '' }) },
      n.kind === 'goal' && '-',
      { text: tr('Execute Goal…', '执行目标…'), run: () => ask(m) },
      { text: tr('Show Dependencies…', '查看依赖…'), run: () => void openDialog(DependencyDialog, { module: m, options: o }) },
      { text: tr('Open pom.xml', '打开 pom.xml'), icon: 'edit', run: () => openPom(m) },
      { text: tr('Copy Path', '复制路径'), icon: 'copy', run: () => services.copyToClipboard(joinPath(root, m.dir)) },
    ];
  };

  return (
    <div className="mvn">
      <Toolbar
        label="Maven"
        items={[
          { icon: 'run', text: tr('Run Selected Goals', '运行选中的目标'), disabled: !goals.length, run: runPicked },
          { icon: 'terminal', text: tr('Execute Goal…', '执行目标…'), disabled: !current, run: () => current && void ask(current) },
          { icon: 'showAsTree', text: tr('Show Dependencies…', '查看依赖…'), disabled: !current, run: () => current && void openDialog(DependencyDialog, { module: current, options: o }) },
          '-',
          {
            icon: 'download', text: tr('Update Dependencies', '更新依赖'), disabled: !current || o.offline, run: () => current && update(current),
            description: o.offline
              ? tr('Not available while Offline is selected.', '勾选了“离线”，不能更新。')
              : tr('Checks the repositories for newer snapshots and missing packages, and compiles. Changes to pom.xml are picked up without this.', '联网检查有没有更新的快照版本、缺少的包，并编译一次。改了 pom.xml 会自动读取，不用点这里。'),
          },
        ]}
      />
      <div className="mvn-options">
        <Checkbox checked={o.skipTests} onChange={(skipTests) => setOptions({ ...o, skipTests })}>{tr('Skip tests', '跳过测试')}</Checkbox>
        <Checkbox checked={o.offline} onChange={(offline) => setOptions({ ...o, offline })}>{tr('Offline', '离线')}</Checkbox>
        <Checkbox checked={o.alsoMake} onChange={(alsoMake) => setOptions({ ...o, alsoMake })}>{tr('With required modules', '连同依赖的模块')}</Checkbox>
      </div>
      <div className="mvn-tree">
        <Tree<Node>
          roots={roots}
          state={state}
          view={view}
          // 默认展开顶层工程与它的生命周期。
          defaultExpanded={(n) => n.kind === 'module' ? n.module!.parent === undefined : n.id.endsWith('/life') && n.module!.parent === undefined}
          multi
          ariaLabel="Maven"
          dataAttrs={{ 'data-tool-window-focus': true, 'data-context': 'mavenTree' }}
          onSelectionChange={setPicked}
          onToggleCheck={(nodes) => nodes.filter((n) => n.kind === 'profile').forEach((n) => toggle(n.title))}
          onActivate={(n) => {
            if (n.kind === 'profile') toggle(n.title);
            else if (n.kind === 'goal') run(n.module!, [n.goal!]);
            else return false;
            return true;
          }}
          onContextMenu={({ x, y, node }) => node && openMenuAt({ left: x, right: x, top: y, bottom: y }, () => menu(node))}
          empty={tr('No Maven modules', '没有 Maven 模块')}
        />
      </div>
    </div>
  );
}

function openPom(m: MavenModule) {
  const p = useProject.getState().project!;
  const path = m.dir ? `${m.dir}/pom.xml` : 'pom.xml';
  // 项目目录下可能有多个仓库，找最深的那个根。
  void rpc('files.locate', { project: p.id, names: [joinPath(p.path, path)] }).then(([f]) => f && services.openFile({ ref: { kind: 'worktree', ...f } }));
}

// ── 依赖 ──

interface DepNode extends TreeNodeLike<DepNode> {
  dep: MavenDependency;
}

function DependencyDialog({ module: m, options }: { module: MavenModule; options: MavenOptions; close: () => void }) {
  const [list, setList] = useState<MavenDependency[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [conflicts, setConflicts] = useState(false);
  const [state] = useState(() => new TreeState());
  const project = useProject.getState().project!.id;
  const taskId = useRef<string | null>(null);
  const read = () => {
    setList(null);
    setError(null);
    runTask(tr('Resolving dependencies…', '正在解析依赖…'), (id) => {
      taskId.current = id;
      return rpc('maven.dependencies', { project, dir: m.dir, profiles: options.profiles, offline: options.offline, taskId: id });
    }).then(setList, (e) => e.code !== 'canceled' && setError(e.message));
  };
  useEffect(() => {
    read();
    // 关掉窗口就不必再等。
    return () => void (taskId.current && rpc('app.cancelTask', { taskId: taskId.current }).catch(() => {}));
  }, []);
  const roots = useMemo(() => {
    const node = (d: MavenDependency, base: string, i: number): DepNode => {
      const id = `${base}/${i}:${coordinates(d)}`;
      return { id, dep: d, children: d.children.length ? d.children.map((c, k) => node(c, id, k)) : undefined };
    };
    return filterTree(list ?? [], query, conflicts).map((d, i) => node(d, '', i));
  }, [list, query, conflicts]);
  const view = useCallback(({ dep: d }: DepNode): NodeView => {
    const why = d.omitted === 'conflict' ? tr(`conflicts with ${d.other}, not used`, `与 ${d.other} 冲突，未采用`) : d.omitted === 'duplicate' ? tr('duplicate', '重复') : d.omitted === 'cycle' ? tr('cycle', '循环') : d.other ? tr(`managed, was ${d.other}`, `由依赖管理指定，原为 ${d.other}`) : '';
    return {
      icon: fileIcon('a.jar'), tooltip: coordinates(d),
      text: [{ text: `${d.artifact}`, main: true, gray: !!d.omitted }, { text: `  ${d.version}`, gray: !d.omitted, color: d.omitted === 'conflict' ? 'var(--fg-error)' : undefined }, { text: `  ${[d.scope, d.optional && tr('optional', '可选'), d.type !== 'jar' && d.type].filter(Boolean).join(' · ')}`, gray: true }, ...(why ? [{ text: `  ${why}`, gray: true }] : [])],
    };
  }, []);
  const n = list ? countConflicts(list) : 0;
  const filtering = !!query.trim() || conflicts;
  return (
    <Dialog title={tr(`Dependencies of ${m.artifactId}`, `${m.artifactId} 的依赖`)} width={760} height={560} sizeKey="maven.dependencies" noPadding>
      <div className="mvn-deps">
        <div className="mvn-deps-bar">
          <SearchField value={query} onChange={setQuery} width={280} placeholder={tr('Filter by name', '按名称筛选')} autoFocus />
          <Checkbox checked={conflicts} disabled={!n} onChange={setConflicts}>{tr(`Conflicts only (${n})`, `只看冲突（${n}）`)}</Checkbox>
          <span className="tw-spacer" />
          <Button onClick={read} disabled={!list && !error}>{tr('Reload', '重新解析')}</Button>
        </div>
        {error ? (
          <pre className="mvn-error selectable">{error}</pre>
        ) : list ? (
          <Tree<DepNode>
            key={String(filtering)}
            roots={roots}
            state={filtering ? undefined : state}
            view={view}
            defaultExpanded={filtering}
            multi={false}
            ariaLabel={tr('Dependencies', '依赖')}
            onContextMenu={({ x, y, node }) =>
              node &&
              openMenuAt({ left: x, right: x, top: y, bottom: y }, [
                { text: tr('Copy Coordinates', '复制坐标'), icon: 'copy', run: () => services.copyToClipboard(coordinates(node.dep)) },
                { text: tr('Copy as XML', '复制为 XML'), run: () => services.copyToClipboard(asXml(node.dep)) },
                { text: tr('Copy Exclusion', '复制排除写法'), run: () => services.copyToClipboard(`<exclusion>\n    <groupId>${node.dep.group}</groupId>\n    <artifactId>${node.dep.artifact}</artifactId>\n</exclusion>`) },
              ])
            }
            empty={tr('No dependencies', '没有依赖')}
          />
        ) : (
          <div className="mvn-wait"><Spinner /><EmptyState lines={[tr('Maven is resolving dependencies. The first time may take a while to download.', 'Maven 正在解析依赖，第一次可能需要下载，请稍候。')]} /></div>
        )}
      </div>
    </Dialog>
  );
}

