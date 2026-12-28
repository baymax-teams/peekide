/** 从别处（MCP、命令行、链接）点过来看改动。 */
import type { FileId } from '@/api/contract';
import { localDiffFile, unversionedDiffFile } from '@/features/diff/request';
import { tr } from '@/i18n';
import type { DiffFile } from '@/services';
import { services } from '@/services';
import { reloadChanges, useChanges } from '@/state/changes';
import { activateToolWindow } from '@/state/layout';
import { notify } from '@/state/notifications';
import { reload, showReview, useReview } from './store';

/** within 是文件就只算它，是目录就算下面的全部；不给则全部。 */
export const under = (within?: FileId) => (f: FileId) => !within || (f.root === within.root && (!within.path || f.path === within.path || f.path.startsWith(`${within.path.replace(/\/$/, '')}/`)));

export async function showChanges({ round = false, within, line }: { round?: boolean; within?: FileId; line?: number }) {
  const show = (key: string, title: string, files: DiffFile[]) => (files.length > 0 && services.openDiff({ key, title, files, index: 0, line }), files.length > 0);
  if (round) {
    useReview.setState({ picked: null });
    await reload();
    const s = useReview.getState();
    if (s.rounds.length) {
      showReview();
      const files = (s.files ?? []).filter((f) => under(within)({ root: f.root!, path: f.path }));
      if (show('review', tr('Changes in This Round', '这一轮的改动'), files)) return;
    }
  }
  // 别的工具刚写完文件就叫过来，文件监听可能还没有反应。
  await reloadChanges(true);
  const s = useChanges.getState().snapshot;
  const match = under(within);
  const files = [...(s?.changelists ?? []).flatMap((l) => l.changes.filter(match).map((c) => localDiffFile(c, l.id))), ...(s?.unversioned ?? []).filter(match).map(unversionedDiffFile)];
  if (!round || !useReview.getState().rounds.length) activateToolWindow('commit');
  if (!show('outside', tr('Changes', '更改'), files)) notify({ content: tr('There are no uncommitted changes here.', '这里没有未提交的改动。') });
}
