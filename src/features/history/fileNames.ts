/** 新建与改名时的名称检查和默认内容。纯函数。 */
import { tr } from '@/i18n';
import { isWindows } from '@/platform';

const RESERVED = /^(con|prn|aux|nul|com\d|lpt\d)(\..*)?$/i;

/** 名称可以带 `/` 一次建出多级目录；返回错误说明，null 为可用。 */
export function nameError(name: string, windows = isWindows): string | null {
  const parts = name.trim().split('/');
  if (parts.some((p) => !p.trim())) return tr('Enter a name', '请填写名称');
  for (const p of parts) {
    if (p === '.' || p === '..' || p.toLowerCase() === '.git') return tr(`“${p}” cannot be used as a name`, `不能使用“${p}”作为名称`);
    if (!windows) continue;
    const bad = /[\\:*?"<>|]/.exec(p);
    if (bad) return tr(`Names cannot contain ${bad[0]}`, `名称里不能有 ${bad[0]}`);
    if (/[. ]$/.test(p)) return tr('Names cannot end with a dot or a space', '名称不能以点或空格结尾');
    if (RESERVED.test(p)) return tr(`“${p}” is reserved by Windows`, `“${p}”是 Windows 保留的名称`);
  }
  return null;
}

/** 改名时默认只选中主名，扩展名留着。 */
export const stemRange = (name: string, directory: boolean): [number, number] => {
  const dot = name.lastIndexOf('.');
  return [0, !directory && dot > 0 ? dot : name.length];
};

/** 粘贴到同一目录或重名时换一个名字：`a.txt` → `a (2).txt`。 */
export function freeName(name: string, directory: boolean, taken: ReadonlySet<string>): string {
  const has = (n: string) => taken.has(n.toLowerCase());
  if (!has(name)) return name;
  const [, at] = stemRange(name, directory);
  for (let i = 2; ; i++) {
    const n = `${name.slice(0, at)} (${i})${name.slice(at)}`;
    if (!has(n)) return n;
  }
}

/** 目录对应的 Java 包名；不在源码根下时为 null。 */
export function javaPackage(dir: string): string | null {
  const m = /(?:^|\/)src\/[^/]+\/java(?:\/(.*))?$/.exec(dir) ?? /^src\/(?!main|test)(.+)$/.exec(dir);
  return m ? (m[1] ?? '').replace(/\//g, '.') : null;
}

/** 按构建工具的惯例放源码的目录里，对应的包名；源码根为空串，别处为 null。显示用，只认有把握的。 */
export function packageOf(dir: string): string | null {
  const m = /(?:^|\/)src\/[^/]+\/(?:java|kotlin|scala|groovy)(?:\/(.*))?$/.exec(dir) ?? /(?:^|\/)src\/((?:com|org|net|cn|edu|gov)(?:\/.*)?)$/.exec(dir);
  return m ? (m[1] ?? '').replace(/\//g, '.') : null;
}

export type JavaKind = 'class' | 'interface' | 'enum' | 'record';
export const isJavaName = (n: string) => /^(?:[\p{L}_$][\p{L}\p{N}_$]*\.)*[\p{L}_$][\p{L}\p{N}_$]*$/u.test(n);

/** 名称可以带包：`dao.UserMapper` 建在下级包里。 */
export function javaFile(dir: string, name: string, kind: JavaKind): { path: string; text: string } {
  const parts = name.split('.');
  const type = parts.pop()!;
  const pkg = [javaPackage(dir), ...parts].filter(Boolean).join('.');
  const body = kind === 'record' ? `public record ${type}() {\n}\n` : `public ${kind} ${type} {\n}\n`;
  return { path: [dir, ...parts, `${type}.java`].filter(Boolean).join('/'), text: `${pkg ? `package ${pkg};\n\n` : ''}${body}` };
}
