import type { ProjectId, TaskArg } from './common';

export interface MavenModule {
  /** 相对项目目录，`/` 分隔；项目目录自身为空串。 */
  dir: string;
  artifactId: string;
  groupId: string;
  version: string;
  packaging: string;
  /** 上级模块的 dir；顶层工程没有。 */
  parent?: string;
  profiles: string[];
  /** 命令行里用的前缀，如 spring-boot。 */
  plugins: string[];
}
export interface MavenDependency {
  group: string;
  artifact: string;
  version: string;
  type: string;
  scope?: string;
  optional?: boolean;
  /** 没有生效的原因。 */
  omitted?: 'duplicate' | 'conflict' | 'cycle';
  /** 冲突时实际采用的版本；没有 omitted 时为依赖管理改动之前的版本。 */
  other?: string;
  children: MavenDependency[];
}

/** 这个项目专用的 settings 文件与本地仓库；缺省按 Maven 自己的规矩。 */
export interface MavenFiles {
  settings?: string;
  localRepository?: string;
}

/** “Maven”窗口里勾选的。Profile 与离线对启动 Java 程序之前的编译、没有自己写 Profile 的配置同样有效。 */
export interface MavenOptions {
  profiles: string[];
  skipTests: boolean;
  offline: boolean;
  /** 连同依赖的模块。 */
  alsoMake: boolean;
}

export interface MavenCommands {
  /** 没有选过时为 null。 */
  'maven.options': { args: { project: ProjectId }; result: MavenOptions | null };
  'maven.setOptions': { args: { project: ProjectId; options: MavenOptions }; result: null };
  'maven.files': { args: { project: ProjectId }; result: MavenFiles };
  'maven.setFiles': { args: { project: ProjectId; files: MavenFiles }; result: null };
  'maven.projects': { args: { project: ProjectId }; result: { modules: MavenModule[]; /** 用户 settings.xml 里的 Profile。 */ profiles: string[] } };
  /** 运行 Maven 解析依赖，可能需要下载，可取消。失败时 code=mavenFailed，message 为 Maven 给出的原因。 */
  'maven.dependencies': { args: { project: ProjectId; dir: string; profiles?: string[]; offline?: boolean } & TaskArg; result: MavenDependency[] };
}
