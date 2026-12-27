import type { FileId } from './changes';
import type { ProjectId, TaskArg } from './common';

export interface SearchQuery {
  text: string;
  regex?: boolean;
  caseSensitive?: boolean;
  words?: boolean;
  /** 文件名过滤，如 `*.java, !*Test.java`。 */
  mask?: string;
  /** 只在这个目录（或单个文件）里找。 */
  dir?: FileId;
  /** 也搜索被忽略的文件。 */
  ignored?: boolean;
}
export interface SearchMatch {
  /** 0 起；列与长度按 UTF-16 码元。 */
  line: number;
  column: number;
  /** 在该行内的长度；跨行时只到行尾。 */
  length: number;
  /** 所在行，去掉行首空白，过长时只截取附近。 */
  text: string;
  /** 匹配处在 text 中的位置。 */
  at: number;
  replacement?: string;
}
export interface SearchResult {
  files: { file: FileId; matches: SearchMatch[] }[];
  total: number;
  /** 达到上限，还有没列出的。 */
  truncated: boolean;
}

export type SymbolKind = 'class' | 'interface' | 'enum' | 'record' | 'struct' | 'trait' | 'object' | 'module' | 'type' | 'function' | 'method' | 'field' | 'constant' | 'statement' | 'heading';
export interface CodeSymbol {
  name: string;
  kind: SymbolKind;
  /** 0 起，指向名字开头。 */
  line: number;
  column: number;
  container?: string;
  depth: number;
}
export type SymbolHit = CodeSymbol & { file: FileId; score: number; positions: number[] };
export type FileHit = FileId & { score: number; /** 命中的字符；inPath 时针对整个路径，否则针对文件名。 */ positions: number[]; inPath?: boolean };

export interface SearchCommands {
  /** 正则写错时 code=invalidRegex，文件过滤写错时 code=invalidMask。可用 app.cancelTask 取消，返回已经找到的部分。 */
  'search.text': { args: { project: ProjectId; query: SearchQuery; limit?: number; replacement?: string } & TaskArg; result: SearchResult };
  /** only 为 [行, 列]；缺省替换该文件的全部匹配。搜索之后又变化过的文件不动，列在 skipped。 */
  'search.replace': {
    args: { project: ProjectId; query: SearchQuery; replacement: string; files: { file: FileId; only?: [number, number][] }[] };
    result: { files: number; replaced: number; skipped: { file: FileId; reason: string }[] };
  };
  /** 按名字模糊查找文件；query 含 `/` 时匹配整个路径。 */
  'search.files': { args: { project: ProjectId; query: string; limit?: number }; result: FileHit[] };
  /** 按名字模糊查找定义；`类.方法` 可限定所在的类。 */
  'search.symbols': { args: { project: ProjectId; query: string; limit?: number; types?: boolean }; result: SymbolHit[] };
  /**
   * 给出 text 与位置时先按类型推断，推得出只返回那一处；否则列出名字完全相同的定义，最可能的在前。
   * qualifier 为点号前面的部分。
   */
  'search.definition': { args: { project: ProjectId; name: string; file: FileId; qualifier?: string; text?: string; line?: number; column?: number }; result: SymbolHit[] };
  /** 一个文件里的定义；不认识的类型为空。 */
  'search.outline': { args: { path: string; text: string }; result: CodeSymbol[] };
}
