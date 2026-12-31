import type { ProjectId, Root } from './common';

/** 主程序自己认识的；其余的由清单说明，见 ext.list。 */
export type BuiltInSdk = 'java' | 'maven' | 'gradle' | 'node' | 'python' | 'go' | 'rust';
export type SdkKind = BuiltInSdk | (string & {});

export interface Sdk {
  id: string;
  kind: SdkKind;
  version: string;
  /** 厂商；Python 为 venv / conda，Rust 为工具链名称。 */
  vendor?: string;
  home: string;
  source: 'detected' | 'manual';
}

export interface ResolvedSdk {
  kind: SdkKind;
  /** 为 null 表示没有满足要求的，不会悄悄换成别的版本。 */
  sdk: Sdk | null;
  /** 要求的版本；没有要求时缺省。 */
  spec?: string;
  /** 'config' | 'project' | 'default' | 'environment' | 'newest'，或声明版本的文件名、虚拟环境目录名。 */
  origin: string;
}

export interface SdkList {
  sdks: Sdk[];
  /** 类别 → Sdk.id。 */
  defaults: Partial<Record<SdkKind, string>>;
}

export interface SdkCommands {
  /** 首次调用会扫描本机，之后返回上次的结果。 */
  'sdk.list': { args: {}; result: SdkList };
  'sdk.scan': { args: {}; result: SdkList };
  /** path 可以是安装目录、bin 目录或可执行文件；不是 SDK 时 code=notSdk。 */
  'sdk.add': { args: { path: string; kind?: SdkKind }; result: Sdk };
  /** 只移除记录，不删文件；以后扫描到也不再列出，除非手动添加。 */
  'sdk.remove': { args: { id: string }; result: null };
  /** 用户看过位置，同意运行这里的程序。只对清单里说明的种类有用。 */
  'sdk.approve': { args: { path: string }; result: null };
  'sdk.setDefault': { args: { kind: SdkKind; id: string | null }; result: null };
  /** 从本机 IDEA 的 SDK 表导入 JDK、Python 与 Go。 */
  'sdk.importIdea': { args: {}; result: { added: number } };
  /** 项目（或其中某个根）实际会用到的 SDK；choices 为项目里明确指定的。 */
  'sdk.project': { args: { project: ProjectId; root?: Root }; result: { resolved: ResolvedSdk[]; choices: Partial<Record<SdkKind, string>> } };
  /** spec：版本要求（如 `17`）、安装目录或 null（恢复自动）。 */
  'sdk.setProject': { args: { project: ProjectId; kind: SdkKind; spec: string | null }; result: null };
}

export interface SdkEvents {
  'sdk.changed': {};
}
