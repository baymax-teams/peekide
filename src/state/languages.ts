/** 用不着的语言可以关掉：不找 SDK，不给运行建议和按钮，不启动语言服务器。与后端 `crates/core/src/languages.rs` 一致。 */
import type { LangServer } from '@/api/contract';
import { tr } from '@/i18n';
import { extText, extensions } from './extensions';
import { useSettingsStore } from './settings';

export interface Language {
  id: string;
  title: string;
  /** 包括哪些。 */
  about: string;
  runs: readonly string[];
}
const OWN: readonly (Omit<Language, 'about'> & { about: () => string })[] = [
  { id: 'java', title: 'Java', about: () => tr('Java and Kotlin, Maven, Gradle', 'Java 与 Kotlin，Maven、Gradle'), runs: ['java', 'jar', 'maven', 'gradle'] },
  { id: 'node', title: 'JavaScript / TypeScript', about: () => tr('Node.js, npm scripts', 'Node.js、npm 脚本'), runs: ['npm', 'node'] },
  { id: 'python', title: 'Python', about: () => '', runs: ['python'] },
  { id: 'go', title: 'Go', about: () => '', runs: ['go'] },
  { id: 'rust', title: 'Rust', about: () => 'Cargo', runs: ['cargo'] },
];
export const languages = (): Language[] => [
  ...OWN.map((l) => ({ ...l, about: l.about() })),
  ...extensions().map((e) => ({ id: e.id, title: e.name, about: extText(e.description), runs: e.runs.map((r) => r.type) })),
];

const NONE: readonly string[] = [];
const off = () => useSettingsStore.getState().settings?.languages.off ?? NONE;
/** 关掉了哪些，逗号隔开。用文字：设置里别的项一变，数组就换成新的，跟着它的编辑器扩展会白白重建。 */
export const useLanguagesOff = () => useSettingsStore((s) => (s.settings?.languages.off ?? NONE).join());
/** 这种运行类型的语言没有关掉；命令、组合不属于哪种语言。 */
export const runTypeOn = (type: string) => !off().length || !languages().some((l) => l.runs.includes(type) && off().includes(l.id));
/** 调试器、语言服务器的编号 → 它所属的语言。 */
const owner = (id: string) => (id === 'typescript' ? 'node' : (extensions().find((e) => [...e.debuggers, ...e.servers].some((x) => x.id === id))?.id ?? id));
export const languageOn = (id: string | LangServer) => !off().includes(owner(id));
