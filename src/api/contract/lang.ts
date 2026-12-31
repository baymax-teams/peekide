import type { FileId } from './changes';
import type { ProjectId, TaskArg } from './common';
import type { SymbolKind } from './search';

export type OwnLangServer = 'java' | 'typescript' | 'python' | 'go' | 'rust';
/** 自带的几种，或者扩展清单里某个服务器的编号。 */
export type LangServer = OwnLangServer | (string & {});

export interface LangStatus {
  server: LangServer;
  /** 程序的名字，如 gopls。 */
  program: string;
  enabled: boolean;
  /**
   * off 没打开；missing 打开了但没安装；ask 这个项目还没问过，denied 不在这个项目里用；
   * idle 装好了，打开相应的文件时启动；starting、busy（正在建索引，见 progress）、ready、failed（见 error）。
   */
  state: 'off' | 'missing' | 'ask' | 'denied' | 'idle' | 'starting' | 'busy' | 'ready' | 'failed';
  /** source：project 项目自带，system 本机已装，app 装在应用目录里。 */
  found: { version: string; path: string; source: 'project' | 'system' | 'app' } | null;
  /** 安装或运行还缺什么；由清单说明的，是缺的那种 SDK 的编号。 */
  lacks: 'jdk21' | 'node' | 'python' | 'go' | 'rustup' | (string & {}) | null;
  /** 安装时执行的命令或下载地址；随 SDK 提供、不用另装的为空。 */
  plan: string;
  progress: string | null;
  /** 占用的内存，字节。 */
  memory: number | null;
  error: { code: string; message: string } | null;
}

/** 编辑器里现在的内容与位置；行列从 0 起。 */
export interface LangPlace {
  project: ProjectId;
  file: FileId;
  text: string;
  line: number;
  column: number;
}
export interface LangTarget {
  file: FileId;
  line: number;
  column: number;
  /** 项目之外的文件（标准库、依赖包），只能看。 */
  external?: boolean;
  text: string;
}
export interface LangEdit {
  from: [number, number];
  to: [number, number];
  text: string;
}
export interface LangItem {
  id: number;
  label: string;
  /** LSP 的类别名：method、field、class、keyword…… */
  kind: string;
  detail: string;
  filter: string;
  text: string;
  edit?: LangEdit;
  /** 自动导入之类要顺带做的改动。 */
  more?: LangEdit[];
  deprecated: boolean;
}

export interface LangCommands {
  /** all：没打开的也查装没装（要运行几个程序，设置页才需要）；否则它们的 found、lacks 都是 null。 */
  'lang.status': { args: { project: ProjectId; all?: boolean }; result: LangStatus[] };
  /** 整种语言打开或关掉：java、node、python、go、rust，或者扩展的编号。 */
  'lang.turn': { args: { language: string; on: boolean }; result: null };
  /** 给出 project 时同时算作同意在这个项目里使用。 */
  'lang.setEnabled': { args: { server: LangServer; enabled: boolean; project?: ProjectId }; result: null };
  /** 服务器会执行项目自带的程序与构建脚本，每个项目问一次。 */
  'lang.allow': { args: { project: ProjectId; server: LangServer; allow: boolean }; result: null };
  /** 进度通过 task.progress 给出。失败时 code=installFailed、programNotFound。 */
  'lang.install': { args: { server: LangServer } & TaskArg; result: null };
  /** 只删除应用目录里的那一份。 */
  'lang.uninstall': { args: { server: LangServer }; result: null };
  'lang.restart': { args: { server: LangServer; project?: ProjectId }; result: null };
  /** 打开文件时提前启动服务器。 */
  'lang.open': { args: LangPlace; result: null };
  'lang.close': { args: { project: ProjectId; file: FileId }; result: null };
  /** 以下几条返回 null 表示没有服务器可问，改用内置的推断。 */
  'lang.definition': { args: LangPlace; result: LangTarget[] | null };
  'lang.references': { args: LangPlace; result: LangTarget[] | null };
  'lang.hover': { args: LangPlace; result: { markdown: string } | null };
  'lang.complete': { args: LangPlace & { typed: string; trigger?: string }; result: { items: LangItem[]; incomplete: boolean } | null };
  'lang.resolve': { args: { project: ProjectId; file: FileId; id: number }; result: { detail: string; markdown: string; more: LangEdit[] } | null };

  /** 不用服务器：点号后面能写的成员；推不出类型时为空。 */
  'search.complete': { args: LangPlace; result: { name: string; kind: SymbolKind; detail: string; owner: string }[] };
}
export interface LangEvents {
  /** 没有 project 时与所有项目有关。 */
  'lang.changed': { project?: ProjectId };
}
