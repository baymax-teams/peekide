/** 语言服务器的状态，以及编辑器问它之前要准备的参数。 */
import type { EditorState } from '@codemirror/state';
import { create } from 'zustand';
import { on, rpc } from '@/api/client';
import type { FileId, LangPlace, LangServer, LangStatus } from '@/api/contract';
import { tr } from '@/i18n';
import { notifyError } from '@/state/notifications';
import { currentProject, useProject } from '@/state/project';
import { runTask } from '@/state/tasks';

export const useLang = create<{ servers: LangStatus[]; loaded: boolean }>(() => ({ servers: [], loaded: false }));

const FILES: [RegExp, LangServer][] = [
  [/\.java$/i, 'java'],
  [/\.[cm]?[jt]sx?$/i, 'typescript'],
  [/\.pyi?$/i, 'python'],
  [/\.go$/i, 'go'],
  [/\.rs$/i, 'rust'],
];
export const serverOf = (path: string): LangServer | null => FILES.find(([re]) => re.test(path))?.[1] ?? null;
export const statusOf = (path: string) => {
  const s = serverOf(path);
  return s ? useLang.getState().servers.find((x) => x.server === s) : undefined;
};
/** 打开了服务器的语言，值得去问一次。 */
export const served = (path: string) => !!statusOf(path)?.enabled;

/** 内置的推断认得的语言，比有服务器的多一种 Kotlin。 */
export const inferable = (path: string) => !!serverOf(path) || /\.kts?$/i.test(path);

export function placeAt(file: FileId, state: EditorState, pos: number): LangPlace {
  const l = state.doc.lineAt(pos);
  return { project: currentProject().id, file: { root: file.root, path: file.path }, text: state.doc.toString(), line: l.number - 1, column: pos - l.from };
}

let turn = 0;
export async function reloadLang() {
  const project = useProject.getState().project?.id;
  if (!project) return useLang.setState({ servers: [], loaded: false });
  const mine = ++turn;
  const servers = await rpc('lang.status', { project }).catch(() => null);
  if (servers && mine === turn && useProject.getState().project?.id === project) useLang.setState({ servers, loaded: true });
}

export const languageName = (s: LangServer) => ({ java: 'Java', typescript: 'JavaScript / TypeScript', python: 'Python', go: 'Go', rust: 'Rust' })[s];

export async function installServer(s: LangStatus): Promise<boolean> {
  try {
    await runTask(tr(`Installing ${s.program}…`, `正在安装 ${s.program}…`), (taskId) => rpc('lang.install', { server: s.server, taskId }));
    return true;
  } catch (e) {
    notifyError(tr(`Cannot Install ${s.program}`, `无法安装 ${s.program}`), e);
    return false;
  }
}

export function initLang() {
  // 进度变化很频繁，合在一起读。
  let timer: ReturnType<typeof setTimeout> | undefined;
  on('lang.changed', (e) => {
    if (e.project && e.project !== useProject.getState().project?.id) return;
    clearTimeout(timer);
    timer = setTimeout(() => void reloadLang(), 80);
  });
  let last: string | undefined;
  const follow = () => {
    const id = useProject.getState().project?.id;
    if (id === last) return;
    last = id;
    useLang.setState({ servers: [], loaded: false });
    void reloadLang();
  };
  useProject.subscribe(follow);
  follow();
}
