import { useEffect, useState } from 'react';
import { getAction } from '@/actions/registry';
import { rpc } from '@/api/client';
import type { AppInfo } from '@/api/contract';
import { tr } from '@/i18n';
import { services } from '@/services';
import { openDialog } from '@/state/dialogs';
import type { DialogProps } from '@/state/dialogs';
import { ActionLink, Dialog } from '@/ui';
import './About.css';
import { Logo } from './Logo';
import { openNotices } from './Notices';

const PLATFORM = { macos: 'macOS', windows: 'Windows', linux: 'Linux' };

function AboutDialog({ close }: DialogProps<void>) {
  const [info, setInfo] = useState<AppInfo | null>(null);
  useEffect(() => void rpc('app.info', {}).then(setInfo, () => {}), []);
  const update = getAction('app.checkUpdates');
  const text = info ? [`SlimStudio ${info.version}`, `${PLATFORM[info.platform]} · Git ${info.git.version || '—'}`, info.git.path].filter(Boolean).join('\n') : '';
  return (
    <Dialog title={tr('About SlimStudio', '关于 SlimStudio')} width={460} onOk={() => close()} okText={tr('Close', '关闭')} cancelText={null} extraButtons={[...(update?.isVisible?.() ? [{ text: tr('Check for Updates…', '检查更新…'), run: () => (close(), void update.run()) }] : []), { text: tr('Copy and Close', '复制并关闭'), run: () => (void services.copyToClipboard(text), close()) }]}>
      <div className="about">
        <Logo size={56} />
        <div className="about-body selectable">
          <div className="about-name">SlimStudio {info?.version}</div>
          <div>{tr('Read, review, run and ship the code AI writes', '看、审、跑、合 AI 写的代码')}</div>
          {info && (
            <div className="secondary">
              {PLATFORM[info.platform]}
              <br />
              Git {info.git.version || '—'}
              <br />
              {info.git.path}
            </div>
          )}
          <div className="about-notice" data-no-autofocus><ActionLink onClick={() => void openNotices()}>{tr('Open-source notices', '开源说明')}</ActionLink></div>
        </div>
      </div>
    </Dialog>
  );
}

export const openAbout = () => openDialog(AboutDialog, {});
