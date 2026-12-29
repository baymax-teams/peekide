/** 本地历史：文件或目录最近的每一次变化，可与现在比较、恢复。 */
import { useCallback, useEffect, useMemo, useState } from 'react';
import { on, rpc, toRpcError } from '@/api/client';
import type { FileId, LocalVersion, LocalVersionKind } from '@/api/contract';
import { DiffPreview } from '@/features/diff/DiffPreview';
import { requestOf } from '@/features/history/requests';
import { tr } from '@/i18n';
import type { DiffFile } from '@/services';
import { services } from '@/services';
import { fileKey } from '@/state/changes';
import { openEditor } from '@/state/layout';
import { notify, notifyError } from '@/state/notifications';
import { currentProject, useProject } from '@/state/project';
import { settled } from '@/state/settled';
import { Button, EmptyState, Spinner, Splitter, confirm, fileIcon, openMenuAt } from '@/ui';
import { Tree } from '@/ui/tree';
import type { NodeView, TreeNodeLike } from '@/ui/tree';
import './local.css';

const KIND: Record<LocalVersionKind, () => string> = {
  edit: () => tr('Edited', '编辑'), change: () => tr('Changed', '变化'), replace: () => tr('Replaced', '全局替换'), rename: () => tr('Renamed', '改名'), delete: () => tr('Deleted', '删除'), restore: () => tr('Restored', '恢复'),
};
const name = (p: string) => p.split('/').pop()!;
const pad = (n: number) => String(n).padStart(2, '0');
const clock = (t: number) => {
  const d = new Date(t);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
};
export function dayTitle(t: number, now = Date.now()): string {
  const start = (x: number) => new Date(x).setHours(0, 0, 0, 0);
  const days = Math.round((start(now) - start(t)) / 86_400_000);
  if (days === 0) return tr('Today', '今天');
  if (days === 1) return tr('Yesterday', '昨天');
  const d = new Date(t);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

interface Node extends TreeNodeLike<Node> {
  title?: string;
  change?: LocalVersion;
}

/** 与现在比较；文件已经不在时右侧为空。 */
const toDiff = (c: LocalVersion, target: FileId, exists: boolean): DiffFile => ({
  root: c.file.root, path: target.path, status: exists ? 'modified' : 'deleted',
  left: { ref: { kind: 'local', project: currentProject().id, hash: c.hash, path: c.file.path }, title: `${dayTitle(c.time)} ${clock(c.time)}` },
  right: exists ? { ref: { kind: 'worktree', ...target }, title: tr('Current version', '当前版本'), editable: true } : { ref: { kind: 'empty' }, title: '' },
});

function LocalHistoryTab({ file, directory }: { file: FileId; directory: boolean }) {
  const [list, setList] = useState<LocalVersion[] | null>(null);
  const [picked, setPicked] = useState<LocalVersion | null>(null);
  const [exists, setExists] = useState(true);
  const load = useCallback(() => rpc('local.list', { project: currentProject().id, file, directory }).then(setList, (e) => (setList([]), notifyError(tr('Local History', '本地历史'), e))), [file.root, file.path]);
  useEffect(() => {
    void load();
    const later = settled(load, 800);
    const mine = (e: { project: string }) => e.project === useProject.getState().project?.id;
    const off = [on('repo.changed', (e) => mine(e) && e.kinds.includes('worktree') && later()), on('files.changed', (e) => mine(e) && later())];
    return () => {
      later.cancel();
      off.forEach((f) => f());
    };
  }, [load]);
  // 目录里的记录各自对应原来的文件；单个文件改过名时都与现在的比较。
  const target = picked && (directory ? picked.file : file);
  useEffect(() => {
    if (!target) return;
    let live = true;
    rpc('content.load', { ref: { kind: 'worktree', root: target.root, path: target.path } }).then((c) => live && setExists(c.exists), () => live && setExists(false));
    return () => {
      live = false;
    };
  }, [picked, list]);

  const roots = useMemo(() => {
    const days: Node[] = [];
    (list ?? []).forEach((change, i) => {
      const title = dayTitle(change.time);
      let day = days[days.length - 1];
      if (day?.title !== title) days.push((day = { id: `d:${title}`, title, children: [] }));
      (day.children as Node[]).push({ id: `${change.time}:${fileKey(change.file)}:${(list ?? []).length - i}`, change });
    });
    return days;
  }, [list]);
  useEffect(() => {
    if (!picked && list?.length) setPicked(list[0]);
  }, [list]);
  const view = useCallback(
    (n: Node): NodeView => {
      if (!n.change) return { text: [{ text: n.title!, main: true, bold: true }] };
      const c = n.change;
      return {
        icon: directory ? fileIcon(c.file.path) : undefined,
        text: [{ text: clock(c.time), main: true }, { text: `  ${KIND[c.kind]()}`, color: c.kind === 'delete' ? 'var(--fg-error)' : undefined, gray: c.kind !== 'delete' }, ...(directory ? [{ text: `  ${name(c.file.path)}` }] : []), ...(c.from ? [{ text: `  ${tr('from', '原名')} ${c.from}`, gray: true }] : [])],
        tooltip: c.file.path,
      };
    },
    [directory],
  );

  const restore = async (c: LocalVersion) => {
    const to = directory ? c.file : file;
    try {
      const now = await rpc('content.load', { ref: { kind: 'worktree', root: to.root, path: to.path } });
      if (now.exists && now.hash === c.hash) return void notify({ content: tr('The file already has this content', '文件现在就是这个内容') });
      if (now.exists && !(await confirm({ title: tr('Restore', '恢复'), message: tr(`Replace the current content of “${name(to.path)}” with the version from ${dayTitle(c.time)} ${clock(c.time)}? The current content stays in local history.`, `用 ${dayTitle(c.time)} ${clock(c.time)} 的内容替换“${name(to.path)}”？现在的内容仍会留在本地历史里。`), okText: tr('Restore', '恢复') }))) return;
      await rpc('content.copy', { from: { kind: 'local', project: currentProject().id, hash: c.hash, path: c.file.path }, file: { root: to.root, path: to.path }, expectedHash: now.exists ? now.hash : null });
      notify({ content: tr(`“${name(to.path)}” was restored`, `已恢复“${name(to.path)}”`), actions: [{ text: tr('Open', '打开'), run: () => services.openFile({ ref: { kind: 'worktree', root: to.root, path: to.path } }) }] });
      await load();
    } catch (e) {
      notifyError(tr('Cannot Restore', '无法恢复'), toRpcError(e));
    }
  };

  if (!list) return <div className="local-wait"><Spinner /></div>;
  if (!list.length) return <EmptyState style={{ height: '100%' }} lines={[tr('No local history yet', '还没有本地历史'), tr('Uncommitted versions of text files are kept for 10 days', '文本文件未提交的每个版本会保留 10 天')]} />;
  return (
    <Splitter
      direction="horizontal" unit="px" storageKey="local.width" defaultSize={280} minFirst={180} minSecond={300} divider="line"
      first={
        <Tree<Node>
          roots={roots}
          view={view}
          defaultExpanded
          multi={false}
          ariaLabel={tr('Versions', '版本')}
          onSelectionChange={([n]) => n?.change && setPicked(n.change)}
          onContextMenu={({ x, y, node }) =>
            node?.change &&
            openMenuAt({ left: x, right: x, top: y, bottom: y }, [
              { text: tr('Restore This Version…', '恢复这个版本…'), icon: 'rollback', run: () => restore(node.change!) },
              { text: tr('Copy Path', '复制路径'), icon: 'copy', run: () => services.copyToClipboard(node.change!.file.path) },
            ])
          }
        />
      }
      second={
        <div className="local-view">
          {picked && (
            <div className="local-bar">
              <span className="ellipsis">{picked.file.path}</span>
              <span className="tw-spacer" />
              <Button onClick={() => void restore(picked)}>{tr('Restore This Version', '恢复这个版本')}</Button>
            </div>
          )}
          <div className="local-diff"><DiffPreview request={picked && target ? requestOf([toDiff(picked, target, exists)], 0, { key: `local-history:${picked.time}:${picked.hash}:${exists}` }) : null} /></div>
        </div>
      }
    />
  );
}

export function openLocalHistory(file: FileId, directory: boolean) {
  const f = { root: file.root, path: file.path };
  openEditor({
    id: `local-history:${fileKey(f)}`, icon: 'searchHistory',
    title: tr(`Local History: ${name(f.path) || currentProject().name}`, `本地历史：${name(f.path) || currentProject().name}`),
    component: LocalHistoryTab, props: { file: f, directory },
  });
}
