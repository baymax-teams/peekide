import { registerActions } from '@/actions/registry';
import { currentFile } from '@/app/actions/git';
import { addDiffMenu, addFileGutter, addFileMenu } from '@/app/fileHooks';
import { openFiles as openTabs } from '@/features/history/target';
import { tr } from '@/i18n';
import { useLayout } from '@/state/layout';
import { useProject } from '@/state/project';
import { registerToolWindow } from '@/state/toolWindows';
import { provide } from '@/services';
import { showChanges } from './outside';
import { ReviewView, useCommentGutter } from './ReviewView';
import { addComment, initReview, startRound, showReview } from './store';

const hasGit = () => (useProject.getState().project?.roots.length ?? 0) > 0;
registerToolWindow({ id: 'review', title: () => tr('AI Review', 'AI 审查'), icon: 'twReview_20', menuIcon: 'twReview', edge: 'left', order: 15, available: (p) => p.roots.length > 0, component: ReviewView });
addFileGutter(useCommentGutter);

const entry = (run: () => void) => ({ text: tr('Comment for the AI…', '写给 AI 的意见…'), icon: 'reviewComment', run });
/** 活动编辑器中光标所在行。 */
function here() {
  const handle = openTabs.get(useLayout.getState().activeEditor ?? '')?.handle;
  const file = currentFile();
  const line = handle?.cursorLine();
  if (!file || line === undefined) return null;
  return { file, line, code: handle?.view?.state.doc.line(line + 1).text ?? '' };
}
const comment = () => {
  const h = here();
  if (h) void addComment(h.file, h.line, h.code);
};
addFileMenu((_, where) => (where === 'editor' && hasGit() ? ['-', entry(comment)] : []));
addDiffMenu((file, line, code) => (hasGit() ? [entry(() => void addComment(file, line, code))] : []));
registerActions(
  { id: 'review.start', text: () => tr('Start a Review Round', '开始一轮 AI 审查'), isEnabled: hasGit, run: () => (showReview(), startRound()) },
  { id: 'review.comment', text: () => tr('Comment for the AI…', '写给 AI 的意见…'), isEnabled: () => hasGit() && !!here(), run: comment },
);
initReview();
provide({ showChanges });
