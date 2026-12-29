import type { ProjectId } from './common';
import type { MavenFiles } from './maven';
import type { RunConfig } from './run';
import type { SdkKind } from './sdk';

/** 其他 IDE 打开过的项目。 */
export interface IdeProject {
  path: string;
  name: string;
  /** 最近一次用哪个打开，例如 “IDEA 2026.1”。 */
  ide: string;
  /** 毫秒；不知道时为 0。 */
  opened: number;
  exists: boolean;
}

/** 没能带过来的部分：指定的 SDK 找不到（改用项目的），或没有对应写法的启动前任务。 */
export type LostPart = { what: 'sdk' | 'before'; name: string };
export type FoundConfig = RunConfig & { source: string; lost?: LostPart[]; temporary?: boolean };
export interface UnsupportedConfig {
  name: string;
  kind: string;
  source: string;
}
export interface IdeSdk {
  kind: SdkKind;
  name: string;
  /** 为 null 表示那边指定了，这台电脑上找不到。 */
  home: string | null;
}

export interface IdeCommands {
  /** 只在用户打开导入窗口时调用。 */
  'ide.projects': { args: {}; result: IdeProject[] };
  /** 会带来什么；不改任何东西。 */
  'ide.setup': { args: { project: ProjectId }; result: { sdks: IdeSdk[]; maven: MavenFiles; items: FoundConfig[]; unsupported: UnsupportedConfig[] } };
  /** 已经在这里设过的不覆盖。names 缺省为全部不是临时的运行配置。 */
  'ide.import': {
    args: { project: ProjectId; names?: string[] };
    result: { sdks: { kind: SdkKind; version: string; home: string }[]; missing: IdeSdk[]; maven: MavenFiles; configs: number; lost: { name: string; lost: LostPart[] }[]; /** 那边当时选中的配置，带过来了才有。 */ selected: string | null; unsupported: UnsupportedConfig[] };
  };
}
