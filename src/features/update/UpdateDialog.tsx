import { useMemo } from 'react';
import { tr } from '@/i18n';
import { renderMarkdown } from '@/features/markdown/render';
import '@/features/markdown/markdown.css';
import type { DialogProps } from '@/state/dialogs';
import { ActionLink, Dialog, ProgressBar, Spinner, openExternal } from '@/ui';
import { RELEASES, cancelDownload, checkNow, currentNotes, download, installAndRestart, skip, useUpdate } from './store';
import type { Release, UpdateStatus } from './store';
import './update.css';

const mb = (n: number) => (n / 1048576).toFixed(1);

function title(s: UpdateStatus): string {
  switch (s.phase) {
    case 'available': return tr(`SlimStudio ${s.release.version} is available`, `SlimStudio ${s.release.version} 可以更新了`);
    case 'downloading': return tr(`Downloading SlimStudio ${s.release.version}`, `正在下载 SlimStudio ${s.release.version}`);
    case 'ready': return tr(`SlimStudio ${s.release.version} is ready to install`, `SlimStudio ${s.release.version} 已下载好`);
    case 'failed': return tr('Update Failed', '更新失败');
    default: return tr('Check for Updates', '检查更新');
  }
}

function Notes({ release }: { release: Release }) {
  const text = currentNotes(release);
  const body = useMemo(
    () => renderMarkdown(text, {
      image: (_src, alt) => alt,
      link: (href, children) => <a href={href} onClick={(e) => (e.preventDefault(), /^https:/i.test(href) && void openExternal(href))}>{children}</a>,
      code: (t) => <pre>{t}</pre>,
    }).body,
    [text],
  );
  return text ? <div className="update-notes md selectable" tabIndex={0}><article>{body}</article></div> : null;
}

export function UpdateDialog({ close }: DialogProps<void>) {
  const s = useUpdate((x) => x.status);
  const later = tr('Later', '以后再说');
  const actions = ((): { okText: string; onOk: () => void; cancelText: string | null } => {
    switch (s.phase) {
      case 'available': return { okText: tr('Download', '下载'), onOk: () => void download(), cancelText: later };
      case 'downloading': return { okText: tr('Hide', '后台下载'), onOk: () => close(), cancelText: tr('Stop', '停止') };
      case 'ready': return { okText: tr('Restart and Update', '重启并更新'), onOk: () => (close(), void installAndRestart()), cancelText: later };
      case 'failed': return { okText: tr('Try Again', '重试'), onOk: () => void (s.release ? download() : checkNow()), cancelText: tr('Close', '关闭') };
      default: return { okText: tr('Close', '关闭'), onOk: () => close(), cancelText: null };
    }
  })();
  const release = 'release' in s ? s.release : null;
  return (
    <Dialog
      title={title(s)} width={release?.notes ? 560 : 420} {...actions}
      onCancel={() => (s.phase === 'downloading' ? void cancelDownload() : close())}
      extraButtons={s.phase === 'available' ? [{ text: tr('Skip This Version', '跳过此版本'), run: () => (skip(s.release.version), close()) }] : []}
    >
      <div className="update">
        {(s.phase === 'checking' || s.phase === 'idle') && <div className="update-line"><Spinner /> {tr('Checking for updates…', '正在检查更新…')}</div>}
        {s.phase === 'upToDate' && <div>{tr('You have the latest version.', '已经是最新版本。')}</div>}
        {s.phase === 'failed' && (
          <>
            <div className="selectable update-error" role="alert">{s.message}</div>
            {s.kept && <div>{tr('The part already downloaded is kept; trying again continues from there.', '已下载的部分还留着，重试时接着下载。')}</div>}
            <div>{tr('You can also download the installer yourself: ', '也可以自己下载安装包：')}<ActionLink onClick={() => void openExternal(RELEASES)}>{tr('open the download page', '打开下载页面')}</ActionLink></div>
          </>
        )}
        {s.phase === 'downloading' && (
          <>
            <ProgressBar value={s.total ? s.received / s.total : null} label={title(s)} />
            <div className="secondary">
              {s.total ? `${mb(s.received)} / ${mb(s.total)} MB` : `${mb(s.received)} MB`}
              {s.waiting && ` · ${tr('Connection lost, trying again…', '连接断开，正在重试…')}`}
            </div>
          </>
        )}
        {s.phase === 'ready' && <div>{tr('SlimStudio closes, installs the update and opens again. Programs started from it are stopped.', 'SlimStudio 会先关闭，装好后自动重新打开。由它启动的程序会一起停止。')}</div>}
        {release && s.phase !== 'failed' && <Notes release={release} />}
      </div>
    </Dialog>
  );
}
