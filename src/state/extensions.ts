/** 由清单说明的语言和框架：有哪些、当前项目里认出了哪些工程。这里和后端一样，不按名字区分是哪一种。 */
import { create } from 'zustand';
import { on, rpc } from '@/api/client';
import type { ExtRun, ExtText, Extension, FoundProject, RunConfig } from '@/api/contract';
import { tr } from '@/i18n';
import { setFileIcons } from '@/ui/Icon';
import { keepStore, useProject } from './project';
import { settled } from './settled';

interface State {
  project: string | null;
  projects: FoundProject[];
}
/** 当前项目里认出的工程。 */
export const useFoundProjects = create<State>(() => ({ project: null, projects: [] }));
keepStore(useFoundProjects);

let all: readonly Extension[] = [];
export const extensions = () => all;

export const extText = (t: ExtText) => (typeof t === 'string' ? t : tr(t.en, t.zh ?? t.en));

/** 只认 `*`，与后端一致。 */
export const matchesName = (pattern: string, name: string) => new RegExp(`^${pattern.split('*').map((s) => s.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*')}$`).test(name);
const baseName = (path: string) => path.slice(path.lastIndexOf('/') + 1);

export function setExtensions(list: readonly Extension[]) {
  all = list;
  setFileIcons(list.flatMap((e) => e.files.filter((f) => f.icon && e.icons[f.icon]).map((f) => ({ test: (name: string) => f.match.some((m) => matchesName(m, name)), icon: e.icons[f.icon!] }))));
}

/** 登记的内容随应用自带，启动时取一次。取不到只是少了这几种，不挡启动。 */
export const loadExtensions = () => rpc('ext.list', {}).then((r) => setExtensions(r.extensions), (e) => console.error(e));

export interface DeclaredRun extends ExtRun {
  /** 可以直接交给 Icon 的名字。 */
  image: string;
}
export const declaredRuns = (): DeclaredRun[] => all.flatMap((e) => e.runs.map((r) => ({ ...r, image: (r.icon && e.icons[r.icon]) || 'ft_anyType' })));
export const declaredRun = (type: string) => declaredRuns().find((r) => r.type === type);

/** 这种类型在当前项目里用不用得上。 */
export const appliesHere = (r: ExtRun) => !r.project || useFoundProjects.getState().projects.some((p) => p.kind === r.project);

export const declaredSdk = (kind: string) => all.flatMap((e) => e.sdks.map((s) => ({ ...s, title: extText(s.name), image: (s.icon && e.icons[s.icon]) || 'ft_anyType' }))).find((s) => s.id === kind);
export const declaredSdkKinds = () => all.flatMap((e) => e.sdks.map((s) => s.id));

/** 行号旁可能有运行按钮、右键可能有“运行”的文件；到底有没有要问后端。 */
export function maybeRunnable(path: string): boolean {
  const name = baseName(path);
  const any = (list: string[]) => list.some((m) => matchesName(m, name));
  return all.some((e) => e.runs.some((r) => r.gutter.some((g) => any(g.files) && !any(g.not))) || e.tests.some((t) => any(t.files)));
}

/** 这个文件由哪个扩展的调试器管。 */
export function declaredDebugger(path: string): string | undefined {
  const name = baseName(path);
  return all.flatMap((e) => e.debuggers).find((d) => d.files.some((f) => matchesName(f, name)))?.id;
}
/** 由清单说明的语言服务器：按编号，或者按它管的文件找。 */
export const declaredServer = (id: string) => all.flatMap((e) => e.servers).find((s) => s.id === id);
export function declaredServerOf(path: string): string | undefined {
  const name = baseName(path);
  return all.flatMap((e) => e.servers).find((s) => s.files.some((f) => matchesName(f, name)))?.id;
}
/** 由清单说明的类型能不能断点调试，与后端一致。 */
export function declaredDebuggable(c: Omit<RunConfig, 'id'>): boolean {
  const r = declaredRun(c.type);
  if (!r?.debug) return false;
  const { if: key, is } = r.debug;
  if (!key) return true;
  const value = String(c[key] ?? '').trim() || r.fields.find((f) => f.key === key)?.options?.[0] || '';
  return is.length ? is.includes(value) : !!value;
}

async function load() {
  const project = useProject.getState().project?.id;
  if (!project) return;
  try {
    const r = await rpc('ext.list', { project });
    if (useProject.getState().project?.id === project) useFoundProjects.setState({ project, projects: r.projects });
  } catch (e) {
    console.error(e);
  }
}

export function initExtensions() {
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
