/** 状态栏：当前文件的语言服务器正在启动或建索引时说一声，否则不占地方。 */
import { currentFile } from '@/app/actions/git';
import { tr } from '@/i18n';
import { services } from '@/services';
import { useLayout } from '@/state/layout';
import { tip } from '@/ui';
import { serverOf, useLang } from './store';
import './lang.css';

export function LangProgress() {
  useLayout((s) => s.activeEditor);
  const file = currentFile();
  const s = useLang((x) => x.servers.find((y) => file && y.server === serverOf(file.path)));
  if (!s?.enabled || !['starting', 'busy', 'failed', 'missing'].includes(s.state)) return null;
  const text = { starting: tr('starting…', '正在启动…'), busy: s.progress ?? '…', failed: tr('failed', '出错'), missing: tr('not installed', '没有安装') }[s.state as 'busy'];
  return (
    <button type="button" className="statusbar-item ellipsis lang-status" onClick={() => services.openSettings('lang')} {...tip(tr('Until it is ready, results come from your source files', '准备好之前，按项目源码推断'))}>
      {s.program}: {text}
    </button>
  );
}
