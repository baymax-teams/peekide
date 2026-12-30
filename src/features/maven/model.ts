/** Maven 面板的数据整理。纯函数。 */
import type { MavenDependency, MavenModule, RunConfig } from '@/api/contract';

export const PHASES = ['clean', 'validate', 'compile', 'test', 'package', 'verify', 'install', 'deploy'];

/** 常见插件的目标；其余插件的目标要读插件包才知道，用“执行目标”手动输入。 */
const GOALS: Record<string, string[]> = {
  'spring-boot': ['run', 'repackage', 'build-image', 'build-info'],
  dependency: ['tree', 'analyze', 'resolve', 'sources', 'purge-local-repository'],
  versions: ['display-dependency-updates', 'display-plugin-updates', 'set'],
  compiler: ['compile', 'testCompile'], surefire: ['test'], failsafe: ['integration-test', 'verify'], jar: ['jar', 'test-jar'], war: ['war', 'exploded'], source: ['jar', 'jar-no-fork'], javadoc: ['javadoc', 'jar'],
  shade: ['shade'], assembly: ['single'], enforcer: ['enforce'], 'mybatis-generator': ['generate'], flyway: ['migrate', 'info', 'repair'], liquibase: ['update', 'status'], exec: ['java', 'exec'], docker: ['build', 'push'], jib: ['build', 'dockerBuild'],
  tomcat7: ['run'], jetty: ['run'], quarkus: ['dev', 'build'], checkstyle: ['check'], spotless: ['check', 'apply'], jacoco: ['report'], protobuf: ['compile'], antlr4: ['antlr4'], 'build-helper': [], resources: ['resources'], install: ['install'], deploy: ['deploy'], clean: ['clean'],
};
export const goalsOf = (plugin: string) => (GOALS[plugin] ?? []).map((g) => `${plugin}:${g}`);

export interface Options {
  profiles: string[];
  skipTests: boolean;
  offline: boolean;
  /** 同时构建依赖的模块。 */
  alsoMake: boolean;
}

/** 顶层工程的目录。 */
export function rootOf(modules: readonly MavenModule[], dir: string): string {
  const seen = new Set<string>();
  let at = dir;
  while (!seen.has(at)) {
    seen.add(at);
    const parent = modules.find((m) => m.dir === at)?.parent;
    if (parent === undefined) break;
    at = parent;
  }
  return at;
}

/** 在顶层工程里用 `-pl` 指定模块，同一工程的其他模块不必先安装到本地仓库。 */
export function configOf(modules: readonly MavenModule[], m: MavenModule, goals: string[], o: Options): Omit<RunConfig, 'id'> {
  const root = rootOf(modules, m.dir);
  const rel = m.dir === root ? '' : root ? m.dir.slice(root.length + 1) : m.dir;
  return {
    type: 'maven',
    name: `${m.artifactId} [${goals.join(' ')}]`,
    goals,
    ...(root ? { cwd: root } : null),
    ...(rel ? { modules: [rel], ...(o.alsoMake ? { alsoMake: true } : null) } : null),
    ...(o.profiles.length ? { profiles: o.profiles } : null),
    ...(o.skipTests ? { skipTests: true } : null),
    ...(o.offline ? { offline: true } : null),
  };
}

/** 更新整个工程的依赖。编译一遍，同一工程的模块才能互相找到；后端见到 -U 会忘掉以前解析好的依赖。 */
export function updateConfig(modules: readonly MavenModule[], m: MavenModule, o: Options, title: string): Omit<RunConfig, 'id'> {
  const dir = rootOf(modules, m.dir);
  const top = modules.find((x) => x.dir === dir) ?? m;
  return { ...configOf(modules, top, ['test-compile'], o), name: `${top.artifactId} [${title}]`, updateSnapshots: true };
}

export const coordinates = (d: Pick<MavenDependency, 'group' | 'artifact' | 'version'>) => `${d.group}:${d.artifact}:${d.version}`;
export const asXml = (d: MavenDependency) =>
  `<dependency>\n    <groupId>${d.group}</groupId>\n    <artifactId>${d.artifact}</artifactId>\n    <version>${d.version}</version>\n${d.scope && d.scope !== 'compile' ? `    <scope>${d.scope}</scope>\n` : ''}</dependency>`;

/** 留下名字含 query 的依赖和它们的上级；conflicts 只看版本冲突。 */
export function filterTree(list: readonly MavenDependency[], query: string, conflicts: boolean): MavenDependency[] {
  const q = query.trim().toLowerCase();
  if (!q && !conflicts) return list as MavenDependency[];
  const own = (d: MavenDependency) => (!q || coordinates(d).toLowerCase().includes(q)) && (!conflicts || d.omitted === 'conflict');
  const walk = (l: readonly MavenDependency[]): MavenDependency[] =>
    l.flatMap((d) => {
      const children = walk(d.children);
      return own(d) || children.length ? [{ ...d, children }] : [];
    });
  return walk(list);
}
export const countConflicts = (list: readonly MavenDependency[]): number => list.reduce((n, d) => n + (d.omitted === 'conflict' ? 1 : 0) + countConflicts(d.children), 0);
