/** 按轮次看 AI 改了什么；写给 AI 的意见。 */
import { create } from 'zustand';
import { on, rpc, toRpcError } from '@/api/client';
import type { FileChange, FileId, ReviewComment, ReviewRound } from '@/api/contract';
import { joinPath } from '@/app/paths';
import { host, hostLink, without } from '@/host';
import { tr } from '@/i18n';
import type { DiffFile } from '@/services';
import { services } from '@/services';
import { activateToolWindow, useLayout } from '@/state/layout';
import { notify, notifyError } from '@/state/notifications';
import { currentProject, keepStore, useProject } from '@/state/project';
import { settled } from '@/state/settled';
import type { ChangeItem } from '@/ui/changes';
import { prompt } from '@/ui';
import { formatDateTime } from './time';

interface State {
  rounds: ReviewRound[];
  comments: ReviewComment[];
  /** 正在看的轮次；null 为最近一轮。 */
  picked: string | null;
  /** 正在看的轮次里的文件；null 为还没读出来。 */
  files: (DiffFile & FileChange)[] | null;
  error: string | null;
  busy: boolean;
}
const EMPTY: State = { rounds: [], comments: [], picked: null, files: null, error: null, busy: false };
export const useReview = create<State>(() => EMPTY);
keepStore(useReview, (s) => ({ ...s, busy: false }));
export const currentRound = (s: State) => s.rounds.find((r) => r.id === s.picked) ?? s.rounds[0];
export const roundTitle = (r: ReviewRound) => (r.title ? `${r.title} · ${formatDateTime(r.time)}` : formatDateTime(r.time));

let seq = 0;
async function loadFiles() {
  const id = ++seq;
  const round = currentRound(useReview.getState());
  if (!round) return useReview.setState({ files: null, error: null });
  try {
    const roots = await rpc('review.changes', { project: currentProject().id, id: round.id });
    if (id !== seq) return;
    const start = tr('Start of the round', '这一轮开始时');
    useReview.setState({
      error: null,
      files: roots.flatMap(({ root, tree, changes }) => changes.map((c): DiffFile & FileChange => ({
        ...c, root,
        left: c.status === 'added' ? { ref: { kind: 'empty' }, title: '' } : { ref: { kind: 'revision', root, rev: tree, path: c.oldPath ?? c.path }, title: start },
        right: c.status === 'deleted' ? { ref: { kind: 'empty' }, title: '' } : { ref: { kind: 'worktree', root, path: c.path }, title: tr('Current version', '当前版本'), editable: true },
      }))),
    });
  } catch (e) {
    if (id !== seq) return;
    const err = toRpcError(e);
    useReview.setState({
      files: null,
      error: err.code === 'roundExpired' ? tr('Git has cleaned up the starting point of this round. Start a new one.', '这一轮的起点已被 Git 清理，请开始新的一轮。')
        : err.code === 'unmerged' ? tr('Resolve the merge conflicts first.', '请先解决合并冲突。') : err.message,
    });
  }
}

export async function reload(files = true) {
  const p = useProject.getState().project;
  if (!p) return;
  const r = await rpc('review.get', { project: p.id });
  if (useProject.getState().project?.id !== p.id) return;
  useReview.setState(r);
  if (files) await loadFiles();
}

export async function startRound() {
  const project = currentProject().id;
  const here = () => useProject.getState().project?.id === project;
  useReview.setState({ busy: true });
  try {
    const { id } = await rpc('review.start', { project });
    if (!here()) return;
    useReview.setState({ picked: id });
    await reload();
  } catch (e) {
    const err = toRpcError(e);
    notifyError(tr('Cannot Start a Round', '无法开始新一轮'), err.code === 'unmerged' ? { ...err, code: 'x', message: tr('Resolve the merge conflicts first', '请先解决合并冲突') } : err);
  } finally {
    if (here()) useReview.setState({ busy: false });
  }
}
export const pickRound = (id: string) => (useReview.setState({ picked: id, files: null }), loadFiles());
export async function removeRound(id: string) {
  await rpc('review.removeRound', { project: currentProject().id, id });
  useReview.setState({ picked: null });
  await reload();
}

export function openFiles(items: readonly ChangeItem[]) {
  const files = useReview.getState().files ?? [];
  const index = Math.max(0, files.findIndex((f) => f.root === items[0]?.root && f.path === items[0]?.path));
  if (files.length) services.openDiff({ key: 'review', title: tr('Changes in This Round', '这一轮的改动'), files, index });
}

/** 在某一行写意见。code 为那一行现在的内容，用来在文件改动后重新找到它。 */
export async function addComment(file: FileId, line: number, code: string) {
  const text = await prompt({ title: tr('Comment for the AI', '写给 AI 的意见'), message: `${file.path}:${line + 1}`, multiline: true, okText: tr('Add', '添加'), width: 480 });
  if (!text?.trim()) return;
  await rpc('review.comment', { project: currentProject().id, file, line, code, text: text.trim() });
  await reload(false);
}
export async function editComment(c: ReviewComment) {
  const text = await prompt({ title: tr('Edit Comment', '修改意见'), message: `${c.file.path}:${c.line + 1}`, value: c.text, multiline: true, okText: tr('Save', '保存'), width: 480, selection: [c.text.length, c.text.length] });
  if (text?.trim()) await rpc('review.comment', { project: currentProject().id, id: c.id, text: text.trim() });
}
export const setResolved = (c: ReviewComment, resolved: boolean) => rpc('review.comment', { project: currentProject().id, id: c.id, resolved });
export const removeComment = (id?: string) => rpc('review.removeComment', { project: currentProject().id, id });

const ask = () => tr('Please address these review comments:', '请处理下面这些审查意见：');
export async function copyForAi() {
  const text = await rpc('review.prompt', { project: currentProject().id });
  if (!text) return;
  await services.copyToClipboard(`${ask()}\n\n${text}\n`);
  notify({ content: without('mcp') ? tr('Copied. Paste it into the conversation with the AI.', '已复制，粘贴到和 AI 的对话里即可。') : tr('Copied. Paste it into your AI client. Clients connected through MCP can read the comments themselves.', '已复制，粘贴给 AI 即可。通过 MCP 接入的 AI 可以自己读取。') });
}

/** 直接发给提供页面的那个程序里的一个对话；省略 id 时新开一个。 */
export async function sendToChat(id?: string) {
  const { chats } = hostLink();
  const project = currentProject();
  const sent = (await rpc('review.get', { project: project.id })).comments.filter((c) => !c.resolved);
  if (!chats || !sent.length) return;
  // 对话不一定就在这个目录里，所以写完整路径。
  const text = sent.map((c) => `${joinPath(c.file.root, c.file.path)}:${c.line + 1}\n    ${c.code.trim()}\n${c.text.trim()}`).join('\n\n');
  try {
    const chat = await chats.send(project.path, `${ask()}\n\n${text}`, id);
    // 点的时候可能已经换了项目，所以记住是哪个项目的。
    const all = () => Promise.all(sent.map((c) => rpc('review.comment', { project: project.id, id: c.id, resolved: true })));
    notify({
      key: 'review.sent',
      content: tr(`Sent ${sent.length} ${sent.length === 1 ? 'comment' : 'comments'} to “${chat.title}”.`, `已把 ${sent.length} 条意见发到对话“${chat.title}”。`),
      actions: [{ text: tr('Show the Conversation', '查看对话'), keepOpen: true, run: () => chats.show(chat.id) }, { text: tr('Mark as Handled', '标为已处理'), run: () => void all().catch((e) => notifyError(tr('Cannot Change the Comments', '无法修改意见'), e)) }],
    });
  } catch (e) {
    notifyError(tr(`Could Not Send to ${host?.name ?? ''}`, `没有发到 ${host?.name ?? ''} 对话`), e);
  }
}

const shown = () => !!useLayout.getState().visible.review;
export function initReview() {
  const later = settled(() => shown() && loadFiles(), 700);
  // 留在后台的项目也会发。
  const mine = (e: { project: string }) => e.project === useProject.getState().project?.id;
  on('review.changed', (e) => {
    if (mine(e)) void reload(shown()).catch(() => {});
  });
  // changes.updated 只在“哪些文件有改动”变了时才发；同一个文件又改了，要靠 repo.changed。
  on('repo.changed', (e) => mine(e) && e.kinds.some((k) => k === 'worktree' || k === 'index' || k === 'head') && later());
  on('files.changed', (e) => mine(e) && later());
  useProject.subscribe((s, prev) => {
    if (s.project?.id === prev.project?.id) return;
    seq++;
    useReview.setState(EMPTY);
    if (s.project) void reload(shown()).catch(() => {});
  });
  useLayout.subscribe((s, prev) => {
    if (s.visible.review && !prev.visible.review) void reload().catch(() => {});
  });
}
export const showReview = () => activateToolWindow('review');
