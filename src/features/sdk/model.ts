/** SDK 的名称与版本要求写法。 */
import type { BuiltInSdk, ResolvedSdk, Sdk, SdkKind } from '@/api/contract';
import { tr } from '@/i18n';
import { declaredSdk, declaredSdkKinds } from '@/state/extensions';
import { fileIcon } from '@/ui/Icon';
import { displayPath } from '@/app/paths';

const OWN: BuiltInSdk[] = ['java', 'maven', 'gradle', 'node', 'python', 'go', 'rust'];
export const sdkKinds = (): SdkKind[] => [...OWN, ...declaredSdkKinds()];
const TITLE: Record<string, string> = { java: 'JDK', maven: 'Maven', gradle: 'Gradle', node: 'Node.js', python: 'Python', go: 'Go', rust: 'Rust' };
export const kindTitle = (k: SdkKind): string => TITLE[k] ?? declaredSdk(k)?.title ?? k;
const KIND_FILE: Record<string, string> = { java: 'A.java', maven: 'pom.xml', gradle: 'build.gradle', node: 'a.js', python: 'a.py', go: 'a.go', rust: 'a.rs' };
/** 内置的借用对应语言的文件图标。 */
export const kindIcon = (k: SdkKind) => (KIND_FILE[k] ? fileIcon(KIND_FILE[k]) : (declaredSdk(k)?.image ?? 'ft_anyType'));

const numbers = (kind: SdkKind, v: string) => {
  const n = (/\d+(?:[._]\d+)*/.exec(v)?.[0] ?? '').split(/[._]/).filter(Boolean).map(Number);
  return kind === 'java' && n[0] === 1 && n.length > 1 ? n.slice(1) : n;
};

/** 平时说的那个版本：Java、Node 只看大版本，其余看前两段。 */
export function shortVersion(s: Sdk): string {
  if (s.kind === 'rust') return s.vendor ?? s.version;
  const n = numbers(s.kind, s.version);
  // 项目里带来的、没写版本的，只说得出在哪个目录。
  return n.slice(0, s.kind === 'java' || s.kind === 'node' ? 1 : 2).join('.') || s.home.split(/[\\/]/).pop()!;
}

/** 配置里记录什么：尽量记版本，换一台机器也能用；版本分不清时才记安装目录。 */
export function specFor(s: Sdk, all: readonly Sdk[]): string {
  const same = all.filter((x) => x.kind === s.kind);
  const short = shortVersion(s);
  if (same.filter((x) => shortVersion(x) === short).length <= 1) return short;
  return same.filter((x) => x.version === s.version).length <= 1 ? s.version : s.home;
}

export const sdkName = (s: Sdk) => [s.version, s.kind === 'rust' ? s.vendor?.split('-')[0] : s.vendor === 'venv' ? tr('virtual env', '虚拟环境') : s.vendor].filter(Boolean).join('  ');

/** 选用依据，例如“由 .nvmrc 指定”。 */
export function originText(r: ResolvedSdk): string {
  switch (r.origin) {
    case 'config': return tr('set in this configuration', '在此配置中指定');
    case 'project': return tr('set for this project', '为此项目指定');
    case 'default': return tr('default', '默认');
    case 'environment': return tr('from environment variables', '取自环境变量');
    case 'newest': return tr('newest installed', '已安装的最新版本');
    default: return r.spec ? tr(`${r.origin} asks for ${r.spec.replace(/\+$/, ' or later')}`, `${r.origin} 要求 ${r.spec.replace(/\+$/, ' 及以上')}`) : r.origin;
  }
}

export const missingText = (r: Pick<ResolvedSdk, 'kind' | 'spec'>) =>
  r.spec ? tr(`${kindTitle(r.kind)} ${r.spec} is not installed`, `没有安装 ${kindTitle(r.kind)} ${r.spec}`) : tr(`${kindTitle(r.kind)} not found`, `没有找到 ${kindTitle(r.kind)}`);

export const homeText = (s: Sdk) => displayPath(s.home);
