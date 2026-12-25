import type { FileId } from './changes';
import type { ProjectId, RepoPath, Root } from './common';

export interface FileEntry {
  name: string;
  /** 相对 root，`/` 分隔。 */
  path: RepoPath;
  kind: 'directory' | 'submodule' | 'file' | 'symlink';
  /** 被 .gitignore 忽略；不在仓库中时缺省。 */
  ignored?: boolean;
}

export interface FilesCommands {
  /**
   * 磁盘上一个目录的内容，目录在前。root 为项目目录或项目中的仓库根。
   * 项目目录自身不是仓库时，其下的仓库各有自己的根，不在这里列出。目录不存在时 code=notFound。
   */
  'files.list': { args: { project: ProjectId; root: Root; path: RepoPath }; result: FileEntry[] };
  /** 把日志、堆栈里的文件名对应到项目里的文件；names 可以是绝对路径、相对 cwd 的路径或路径的后半段。找不到的为 null。 */
  'files.locate': { args: { project: ProjectId; cwd?: string; names: string[] }; result: (FileId | null)[] };
}

export interface FilesEvents {
  /** 不含仓库的项目里文件有变化；paths 为 null 表示变化太多，应全部重读。仓库中的变化见 repo.changed。 */
  'files.changed': { project: ProjectId; root: Root; paths: RepoPath[] | null };
}
