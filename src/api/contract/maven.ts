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

export interface MavenCommands {
  'maven.projects': { args: { project: ProjectId }; result: { modules: MavenModule[]; /** 用户 settings.xml 里的 Profile。 */ profiles: string[] } };
  /** 运行 Maven 解析依赖，可能需要下载，可取消。失败时 code=mavenFailed，message 为 Maven 给出的原因。 */
  'maven.dependencies': { args: { project: ProjectId; dir: string; profiles?: string[]; offline?: boolean } & TaskArg; result: MavenDependency[] };
}
