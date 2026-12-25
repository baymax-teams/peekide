/** 最近打开过的文件，按项目记住。 */
import type { FileId } from '@/api/contract';
import { FileTab } from '@/features/history/FileTab';
import { fileKey } from '@/state/changes';
import { useLayout } from '@/state/layout';
import { useProject } from '@/state/project';
import { getSettings, setUiState } from '@/state/settings';

const LIMIT = 50;
const key = (project: string) => `recentFiles:${project}`;

export function recentFiles(): FileId[] {
  const p = useProject.getState().project;
  return p ? ((getSettings().ui[key(p.path)] as [string, string][] | undefined) ?? []).map(([root, path]) => ({ root, path })) : [];
}

export const pushRecent = (list: readonly FileId[], f: FileId): FileId[] => [f, ...list.filter((x) => fileKey(x) !== fileKey(f))].slice(0, LIMIT);

export function trackRecent() {
  let last: string | null = null;
  useLayout.subscribe(({ activeEditor, editors }) => {
    if (activeEditor === last) return;
    last = activeEditor;
    const p = useProject.getState().project;
    const tab = editors.find((e) => e.id === activeEditor);
    if (!p || tab?.component !== FileTab || tab.props.rev) return;
    const { root, path } = tab.props.file as FileId;
    setUiState(key(p.path), pushRecent(recentFiles(), { root, path }).map((f) => [f.root, f.path]));
  });
}
