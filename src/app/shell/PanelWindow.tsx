/** 独立窗口：只有一个工具窗口。少数操作会就地打开标签（例如解决冲突），这时上面多出编辑区。 */
import { useLayout } from '@/state/layout';
import { useToolWindows } from '@/state/toolWindows';
import { EditorArea } from './EditorArea';
import { RegisteredToolWindow } from './ToolWindows';
import './shell.css';

export function PanelWindow({ id }: { id: string }) {
  const def = useToolWindows().find((d) => d.id === id);
  const editing = useLayout((s) => s.editors.length > 0);
  return (
    <div className="shell shell-panel">
      <div className="islands" style={{ gridTemplateColumns: 'minmax(0, 1fr)', gridTemplateRows: editing ? 'minmax(0, 1fr) minmax(0, 1fr)' : 'minmax(0, 1fr) 0' }}>
        {def && <RegisteredToolWindow def={def} shown style={{ gridRow: '1' }} />}
        <EditorArea style={editing ? { gridRow: '2' } : { display: 'none' }} />
      </div>
    </div>
  );
}
