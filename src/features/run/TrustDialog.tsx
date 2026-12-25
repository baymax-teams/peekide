/** 项目自带的运行配置第一次运行前，把会执行的内容原样给用户看。 */
import type { RunConfig } from '@/api/contract';
import { tr } from '@/i18n';
import { openDialog } from '@/state/dialogs';
import type { DialogProps } from '@/state/dialogs';
import { Banner, Dialog } from '@/ui';
import { typeTitle } from './text';
import './run.css';

function TrustDialog({ configs, close }: DialogProps<boolean> & { configs: RunConfig[] }) {
  return (
    <Dialog title={tr('Run Configurations From the Project', '项目自带的运行配置')} width={640} onOk={() => close(true)} okText={tr('Trust and Run', '信任并运行')}>
      <Banner type="warning">{tr('These come with the project, not from you. They can run any command on this computer.', '这些配置随项目而来，不是你创建的。它们可以在这台电脑上执行任意命令。')}</Banner>
      <div className="run-trust">
        {configs.map((c) => (
          <section key={c.name}>
            <h4>{c.name} <span className="secondary">{typeTitle(c.type)}</span></h4>
            <pre className="mono selectable">{details(c)}</pre>
          </section>
        ))}
      </div>
    </Dialog>
  );
}

/** 除名称、类型外的全部字段。 */
const details = (c: RunConfig) =>
  Object.entries(c)
    .filter(([k]) => !['id', 'name', 'type', 'folder'].includes(k))
    .map(([k, v]) => `${k}: ${typeof v === 'string' ? v : JSON.stringify(v)}`)
    .join('\n');

export const confirmTrust = async (configs: RunConfig[]) => !!(await openDialog(TrustDialog, { configs }));
