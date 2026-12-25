import type { FileId } from './changes';
import type { ProjectId } from './common';

/** edit 在应用里保存；change 其他途径的变化；delete 为删除前的最后内容。 */
export type LocalVersionKind = 'edit' | 'change' | 'replace' | 'rename' | 'delete' | 'restore';
export interface LocalVersion {
  /** 毫秒。 */
  time: number;
  kind: LocalVersionKind;
  file: FileId;
  /** 内容用 `{ kind: 'local', project, hash, path }` 读取。 */
  hash: string;
  size: number;
  /** 改名前的路径。 */
  from?: string;
}

export interface LocalCommands {
  /** 本地历史，新的在前。文件改过名时接着列旧名字下的记录。 */
  'local.list': { args: { project: ProjectId; file: FileId; directory?: boolean }; result: LocalVersion[] };
}
