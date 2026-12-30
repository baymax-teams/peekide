import type { FileId } from './changes';
import type { ProjectId, RepoPath, Root } from './common';

export interface FileEntry {
  name: string;
  /** 相对 root，`/` 分隔。 */
  path: RepoPath;
  kind: 'directory' | 'submodule' | 'file' | 'symlink';
  /** 被 .gitignore 忽略；不在仓库中时缺省。 */
  ignored?: boolean;
  /** 目录里只有一个子目录时，一路往下的名字：`com` 之下是 `["example", "shop"]`。并排的目录太多时不查，缺省。 */
  only?: string[];
}

export interface FilesCommands {
  /**
   * 磁盘上一个目录的内容，目录在前。root 为项目目录或项目中的仓库根。
   * 项目目录自身不是仓库时，其下的仓库各有自己的根，不在这里列出。目录不存在时 code=notFound。
   */
  'files.list': { args: { project: ProjectId; root: Root; path: RepoPath }; result: FileEntry[] };
  'files.isDirectory': { args: { path: string }; result: boolean };
  /** 把日志、堆栈里的文件名对应到项目里的文件；names 可以是绝对路径、相对 cwd 的路径或路径的后半段。找不到的为 null。 */
  'files.locate': { args: { project: ProjectId; cwd?: string; names: string[] }; result: (FileId | null)[] };
  /** 新建文件或目录，缺少的上级目录一并建好。已存在时 code=alreadyExists（details.path）。 */
  'files.create': { args: { project: ProjectId; file: FileId; directory?: boolean; text?: string }; result: null };
  /** 改名或移动。已跟踪的文件由 git 移动。任一目标已存在时什么都不做，code=alreadyExists。 */
  'files.move': { args: { project: ProjectId; items: { from: FileId; to: FileId }[] }; result: null };
  /** 复制文件或整个目录（不含其中的 .git）。 */
  'files.copy': { args: { project: ProjectId; items: { from: FileId; to: FileId }[] }; result: null };
  /** 移到回收站。 */
  'files.trash': { args: { project: ProjectId; files: FileId[] }; result: null };
}

export interface FilesEvents {
  /** 不含仓库的项目里文件有变化；paths 为 null 表示变化太多，应全部重读。仓库中的变化见 repo.changed。 */
  'files.changed': { project: ProjectId; root: Root; paths: RepoPath[] | null };
}
