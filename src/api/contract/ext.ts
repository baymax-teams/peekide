import type { ProjectId } from './common';

/** 一句话，或者按语言分开。 */
export type ExtText = string | { en: string; zh?: string };

/** 清单里说明的一栏，见后端 `modules/ext/manifest.rs`。 */
export interface ExtField {
  key: string;
  /** choice：选项要运行一条命令才知道，用 run.choices 取。 */
  kind: 'text' | 'file' | 'args' | 'select' | 'choice' | 'sdk';
  label: ExtText;
  /** 请用户选的时候怎么称呼它。 */
  title?: ExtText;
  placeholder?: string;
  more: boolean;
  /** 没填也能存，运行前再问，问到的记在本机。 */
  ask: boolean;
  /** 第一项是缺省值。 */
  options?: string[];
  sdk?: string;
}
export interface ExtRun {
  type: string;
  name: ExtText;
  icon: string | null;
  /** 只在有这种工程的项目里露面。 */
  project: string | null;
  fields: ExtField[];
  /** 一行说明，里面的 `${字段:缺省}` 要换掉。 */
  summary: string | null;
  /** 输出里出现这句话才算就绪；没有时启动就算。 */
  ready: string | null;
  controls: { id: string; name: ExtText; icon: string }[];
  gutter: { files: string[]; not: string[] }[];
  /** 有它才取测试结果；again 是重跑其中几个时，名字拼成正则写进哪一栏。 */
  results: { format: string; again?: string } | null;
  /** 有它才能断点调试；`if` 那一栏的值要在 `is` 里，`is` 为空时有值就行。 */
  debug: { if?: string; is: string[] } | null;
}
export interface Extension {
  id: string;
  version: string;
  name: string;
  description: ExtText;
  /** 清单里写的图标路径 → 可以直接显示的地址。 */
  icons: Record<string, string>;
  files: { id: string; name: string; match: string[]; icon: string | null }[];
  runs: ExtRun[];
  projects: { id: string; name: ExtText; icon: string | null }[];
  sdks: { id: string; name: ExtText; icon: string | null }[];
  tests: { files: string[]; project: string | null; run: string }[];
  debuggers: { id: string; name: string; files: string[] }[];
  /** 语言服务器；name 是语言的名字。 */
  servers: { id: string; name: string; files: string[]; about: ExtText }[];
  /** 这个版本用不了的部分。 */
  skipped: string[];
}
/** 在项目里认出的一个工程。 */
export interface FoundProject {
  kind: string;
  /** 相对项目目录，就是项目目录时为空串。 */
  dir: string;
  name: string;
}

export interface ExtCommands {
  /** 由清单说明的语言和框架；给出 project 时一并认出项目里有哪些工程。只读文件。 */
  'ext.list': { args: { project?: ProjectId }; result: { extensions: Extension[]; projects: FoundProject[] } };
}
