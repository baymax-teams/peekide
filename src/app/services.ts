/** 外壳对其他功能提供的服务。 */
import { rpc } from '@/api/client';
import { without } from '@/host';
import { tr } from '@/i18n';
import { provide, services } from '@/services';
import { notifyError } from '@/state/notifications';
import { writeClipboard } from './editing';
import { joinPath } from './paths';
import { initRepository, openProjectDialog } from './projects';

export function provideShellServices() {
  provide({
    initRepository,
    openProjectDialog,
    copyToClipboard: writeClipboard,
    openExternal({ root, path }, line) {
      if (without('desktop')) return services.openFile({ ref: { kind: 'worktree', root, path }, line: line && line - 1 });
      rpc('app.openInEditor', { path: joinPath(root, path), line }).catch((e) => notifyError(tr('Cannot Open File', '无法打开文件'), e));
    },
  });
}
