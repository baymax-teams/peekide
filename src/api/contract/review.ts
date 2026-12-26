import type { FileId } from './changes';
import type { FileChange, Hash, ProjectId, Root } from './common';

/** 一轮：从某一刻起到现在。 */
export interface ReviewRound {
  id: string;
  /** 毫秒。 */
  time: number;
  title: string;
}
export interface ReviewComment {
  id: string;
  time: number;
  file: FileId;
  /** 从 0 起；文件改过之后按当时那一行的内容重新定位。 */
  line: number;
  code: string;
  text: string;
  resolved: boolean;
  /** AI 处理后的说明。 */
  reply?: string;
}

export interface ReviewCommands {
  /** 轮次新的在前。 */
  'review.get': { args: { project: ProjectId }; result: { rounds: ReviewRound[]; comments: ReviewComment[] } };
  /** 记下工作区此刻的内容，之后以它为起点比较；不碰暂存区、分支与提交历史。 */
  'review.start': { args: { project: ProjectId; title?: string }; result: { id: string } };
  /** 这一轮开始时与现在相比的改动，提交过的也算。tree 可当作版本号读取起点的内容。 */
  'review.changes': { args: { project: ProjectId; id: string }; result: { root: Root; tree: Hash; changes: FileChange[] }[] };
  'review.removeRound': { args: { project: ProjectId; id: string }; result: null };
  /** 省略 id 为新建。 */
  'review.comment': { args: { project: ProjectId; id?: string; file?: FileId; line?: number; code?: string; text?: string; resolved?: boolean }; result: string };
  /** 省略 id 时清掉全部已处理的。 */
  'review.removeComment': { args: { project: ProjectId; id?: string }; result: null };
  /** 未处理的意见，写成可以直接交给 AI 的文字。 */
  'review.prompt': { args: { project: ProjectId }; result: string };
}
export interface ReviewEvents {
  'review.changed': { project: ProjectId };
}
