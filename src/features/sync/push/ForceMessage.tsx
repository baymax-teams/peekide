/** 强制推送的确认：列出会从远程分支上消失的提交。 */
import type { PushPreview, PushSpec } from '@/api/contract';
import { plural, tr } from '@/i18n';
import { isMulti, repoName } from '../common';
import { targetName } from './texts';

/** 一个要强制推送的目标，和用户看到的那份预览。 */
export interface ForceTarget {
  spec: PushSpec;
  preview: Pick<PushPreview, 'overwritten' | 'totalOverwritten' | 'overwritesOthers'>;
}

export function ForceMessage({ items }: { items: readonly ForceTarget[] }) {
  const names = [...new Set(items.map((i) => targetName(i.spec.target)))];
  const lost = items.filter((i) => i.preview.totalOverwritten > 0);
  return (
    <>
      <p className="force-text">{names.length === 1 ? tr(`You're going to force push to '${names[0]}'.`, `即将强制推送到“${names[0]}”。`) : tr("You're going to force push.", '即将强制推送。')}</p>
      {lost.map(({ spec, preview: { overwritten, totalOverwritten: n, overwritesOthers } }) => {
        const where = isMulti() ? `${repoName(spec.root)}: ${targetName(spec.target)}` : targetName(spec.target);
        return (
          <section key={spec.root}>
            <p className="force-text">
              {overwritesOthers
                ? tr(`${n} ${plural(n, 'commit', 'commits')} will be removed from ${where}, including commits by other people:`, `下列 ${n} 个提交会从 ${where} 上消失，其中有其他人的提交：`)
                : tr(`${n} ${plural(n, 'commit', 'commits')} will be removed from ${where}:`, `下列 ${n} 个提交会从 ${where} 上消失：`)}
            </p>
            <div className="force-list" tabIndex={0} role="list" aria-label={where}>
              {overwritten.map((c) => (
                <div key={c.hash} role="listitem" className="force-commit">
                  <code>{c.hash.slice(0, 8)}</code>
                  <span className="ellipsis" title={c.subject}>{c.subject}</span>
                  <span className="secondary">{c.author.name}</span>
                </div>
              ))}
              {n > overwritten.length && <div className="secondary">{tr(`… and ${n - overwritten.length} more`, `……另有 ${n - overwritten.length} 个`)}</div>}
            </div>
          </section>
        );
      })}
      <p className="force-text">
        {lost.length ? tr('Are you sure you want to proceed?', '确定要继续吗？') : tr('No commits will be removed from the remote. Are you sure you want to proceed?', '不会去掉远程上的任何提交。确定要继续吗？')}
      </p>
    </>
  );
}
