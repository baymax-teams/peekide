import { useMemo, useState } from 'react';
import type { FileId, ReviewComment } from '@/api/contract';
import type { FileContext } from '@/app/fileHooks';
import { host, hostLink } from '@/host';
import { tr } from '@/i18n';
import { services } from '@/services';
import { fileKey } from '@/state/changes';
import { currentProject } from '@/state/project';
import { Button, Checkbox, EmptyState, IconButton, Select, Spinner, Splitter, confirm, cx, openMenuAt } from '@/ui';
import { ChangesTree, useChangesTree } from '@/ui/changes';
import type { GutterSlot } from '@/ui/editor';
import { copyForAi, currentRound, editComment, openFiles, pickRound, reload, removeComment, removeRound, roundTitle, sendToChat, setResolved, startRound, useReview } from './store';
import './review.css';

const name = (p: string) => p.split('/').pop()!;
const openAt = (c: ReviewComment) => services.openFile({ ref: { kind: 'worktree', ...c.file }, line: c.line });

export function ReviewView() {
  const s = useReview();
  const round = currentRound(s);
  if (!round)
    return (
      <EmptyState
        style={{ height: '100%', padding: '0 20px' }}
        lines={[
          tr('Start a round before you let the AI work.', '让 AI 动手之前，先开始一轮。'),
          tr('Everything it changes from then on is listed here, committed or not.', '之后它改过的内容都会列在这里，提交过的也算。'),
          { link: tr('Start a Round', '开始一轮'), onClick: () => void startRound() },
        ]}
      />
    );
  return (
    <div className="review">
      <div className="review-bar">
        <Select aria-label={tr('Round', '轮次')} className="review-rounds" value={round.id} options={s.rounds.map((r) => ({ value: r.id, label: roundTitle(r) }))} onChange={(id) => void pickRound(id)} />
        <IconButton icon="add" text={tr('Start a New Round', '开始新一轮')} disabled={s.busy} onClick={() => void startRound()} />
        <IconButton icon="refresh" text={tr('Refresh', '刷新')} onClick={() => void reload()} />
        <IconButton icon="delete" text={tr('Forget This Round', '不再保留这一轮')} onClick={() => void removeRound(round.id)} />
      </div>
      <Splitter direction="vertical" storageKey="review.split" defaultSize={0.62} minFirst={120} minSecond={120} first={<Files />} second={<Comments />} />
    </div>
  );
}

function Files() {
  const files = useReview((s) => s.files);
  const error = useReview((s) => s.error);
  const tree = useChangesTree();
  const items = useMemo(() => files ?? [], [files]);
  if (error) return <EmptyState style={{ height: '100%', padding: '0 16px' }} lines={[error]} />;
  if (!files) return <div className="review-wait"><Spinner /></div>;
  const [plus, minus] = files.reduce(([a, d], f) => [a + (f.additions ?? 0), d + (f.deletions ?? 0)], [0, 0]);
  return (
    <div className="review-part">
      {files.length > 0 && <div className="review-sum secondary">{tr(`${files.length} files changed`, `${files.length} 个文件有改动`)} <span className="review-plus">+{plus}</span> <span className="review-minus">−{minus}</span></div>}
      <ChangesTree
        controller={tree} items={items} grouping={{ directory: true, repository: true }} showLineStats
        onOpen={(i) => openFiles([i])}
        onContextMenu={({ x, y, node }) => {
          if (!node) return;
          const picked = tree.selectedItems();
          openMenuAt({ left: x, right: x, top: y, bottom: y }, () => [
            { text: tr('Show Diff', '显示差异'), icon: 'diff', disabled: !picked.length, run: () => openFiles(picked) },
            { text: tr('Jump to Source', '跳转到源'), icon: 'edit', disabled: picked[0]?.status === 'deleted', run: () => picked[0] && services.openFile({ ref: { kind: 'worktree', root: picked[0].root, path: picked[0].path } }) },
          ]);
        }}
        ariaLabel={tr('Changes in this round', '这一轮的改动')} empty={tr('Nothing has changed since this round started', '这一轮开始以来还没有改动')}
      />
    </div>
  );
}

function Comments() {
  const comments = useReview((s) => s.comments);
  const open = comments.filter((c) => !c.resolved).length;
  const clear = async () => {
    if (await confirm({ title: tr('Remove Handled Comments', '清除已处理的意见'), message: tr('The comments and their replies are removed.', '这些意见和回复会被删除。'), okText: tr('Remove', '清除') })) await removeComment();
  };
  return (
    <div className="review-part">
      <div className="review-head">
        <b>{tr('Comments', '意见')}</b>
        <span className="secondary">{open > 0 && tr(`${open} open`, `${open} 条未处理`)}</span>
        <span className="review-gap" />
        {open < comments.length && <IconButton icon="delete" text={tr('Remove Handled Comments…', '清除已处理的意见…')} onClick={() => void clear()} />}
        {hostLink().chats ? <SendButton disabled={!open} /> : <Button disabled={!open} onClick={() => void copyForAi()}>{tr('Copy for AI', '复制给 AI')}</Button>}
      </div>
      <div className="review-list">
        {!comments.length && <div className="review-hint secondary">{tr('Right-click a line in the editor or in a diff to leave a comment.', '在编辑器或差异里右键某一行，就能写下意见。')}</div>}
        {comments.map((c) => (
          <div key={c.id} className={cx('review-item', c.resolved && 'review-done')}>
            <Checkbox checked={c.resolved} onChange={(v) => void setResolved(c, v)} tooltip={tr('Handled', '已处理')} aria-label={tr('Handled', '已处理')} />
            <div className="review-body">
              <button type="button" className="review-where" onClick={() => openAt(c)} title={c.file.path}>{name(c.file.path)}:{c.line + 1}</button>
              <div className="review-text selectable" onDoubleClick={() => void editComment(c)}>{c.text}</div>
              {c.reply && <div className="review-reply selectable">{c.reply}</div>}
            </div>
            <IconButton icon="edit" size="inline" text={tr('Edit…', '修改…')} onClick={() => void editComment(c)} />
            <IconButton icon="closeSmall" size="inline" text={tr('Delete', '删除')} onClick={() => void removeComment(c.id)} />
          </div>
        ))}
      </div>
    </div>
  );
}

/** 由别的程序提供页面、而它有 AI 对话时：选一个，直接发过去。 */
function SendButton({ disabled }: { disabled: boolean }) {
  const [busy, setBusy] = useState(false);
  const send = (id?: string) => {
    setBusy(true);
    void sendToChat(id).finally(() => setBusy(false));
  };
  const menu = async (at: HTMLElement) => {
    const list = await hostLink().chats!.list(currentProject().path).catch(() => []);
    openMenuAt(at, () => [
      list.length > 0 && { header: tr(`${host?.name ?? ''} Conversations`, `${host?.name ?? ''} 对话`) },
      ...list.map((c) => ({ text: c.title, trailing: c.busy ? tr('working, will queue', '工作中，会排队') : c.current ? tr('open now', '当前打开') : undefined, run: () => send(c.id) })),
      '-',
      { text: tr('New Conversation', '新对话'), icon: 'add', run: () => send() },
      { text: tr('Copy Only', '只复制'), icon: 'copy', run: () => void copyForAi() },
    ]);
  };
  return <Button disabled={disabled || busy} aria-haspopup="menu" onClick={(e) => void menu(e.currentTarget)}>{tr('Send to a Conversation', '发到对话')}</Button>;
}

/** 编辑器里有意见的行旁边的标记。 */
export function useCommentGutter({ file, rev, text }: FileContext): GutterSlot | null {
  const comments = useReview((s) => s.comments);
  const key = fileKey(file as FileId);
  const lines = useMemo(() => {
    const own = rev ? [] : comments.filter((c) => !c.resolved && fileKey(c.file) === key);
    if (!own.length) return null;
    // 编辑还没保存时后端不知道新的行号，这里按内容就近对应。
    const doc = text.split('\n');
    const at = new Map<number, ReviewComment[]>();
    for (const c of own) {
      let line = c.line;
      for (let d = 0; d < doc.length; d++) {
        const hit = [c.line - d, c.line + d].find((i) => doc[i]?.trim() === c.code.trim());
        if (hit !== undefined) {
          line = hit;
          break;
        }
      }
      at.set(line, [...(at.get(line) ?? []), c]);
    }
    return at;
  }, [comments, key, rev, text]);
  return useMemo(() => {
    if (!lines) return null;
    return {
      id: 'review', width: 16,
      cell: (line) => {
        const list = lines.get(line);
        return list ? { key: `review:${list.map((c) => c.id).join()}`, icon: 'reviewComment', title: list.map((c) => c.text).join('\n\n'), role: 'button' } : null;
      },
      onClick: ({ line }) => {
        const c = lines.get(line)?.[0];
        if (c) void editComment(c);
      },
    } satisfies GutterSlot;
  }, [lines]);
}
