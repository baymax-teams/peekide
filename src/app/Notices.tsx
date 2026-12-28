/** 开源说明：用了谁的代码、图标、字体与库，各按什么许可。内容就是仓库里的 NOTICE，随安装包一起分发。 */
import notice from '../../NOTICE?raw';
import { tr } from '@/i18n';
import { openDialog } from '@/state/dialogs';
import type { DialogProps } from '@/state/dialogs';
import { Dialog } from '@/ui';
import './About.css';

function NoticesDialog({ close }: DialogProps<void>) {
  return (
    <Dialog title={tr('Open-Source Notices', '开源说明')} width={760} onOk={() => close()} okText={tr('Close', '关闭')} cancelText={null}>
      <pre className="about-notices selectable" tabIndex={0}>{notice.trim()}</pre>
    </Dialog>
  );
}

export const openNotices = () => openDialog(NoticesDialog, {});
