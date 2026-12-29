/** “终端”工具窗口。 */
import { useEffect } from 'react';
import { useTabActive } from '@/app/toolWindowContext';
import { tr } from '@/i18n';
import { notifyError } from '@/state/notifications';
import { IconButton, Tabs, openMenuAt } from '@/ui';
import type { MenuEntry } from '@/ui';
import { TerminalHost } from './TerminalHost';
import { closeTerminal, defaultShell, ensureTerminal, loadShells, newTerminal, setDefaultShell, showTerminal, terminalsOf, useTerminals } from './store';

const guard = (p: Promise<unknown>) => void p.catch((e) => notifyError(tr('Cannot Open the Terminal', '无法打开终端'), e));

export function TerminalView() {
  const s = useTerminals();
  const { focus } = s;
  const { tabs, active } = terminalsOf(s);
  const shown = useTabActive();
  // 打开窗口时没有终端就新建一个。
  useEffect(() => {
    if (shown) guard(ensureTerminal());
  }, [shown]);
  const menu = async (at: Element) => {
    const shells = await loadShells();
    const current = defaultShell(shells);
    openMenuAt(at, [
      ...shells.map((s): MenuEntry => ({ text: s.name, icon: 'terminal', run: () => guard(newTerminal({ shell: s.id })) })),
      '-',
      { text: tr('Default', '默认使用'), submenu: shells.map((s) => ({ text: s.name, checked: s.id === current?.id, run: () => setDefaultShell(s.id) })) },
    ]);
  };
  return (
    <div className="terms">
      <div className="terms-bar">
        {tabs.length > 0 && (
          <Tabs
            variant="tool"
            tabs={tabs.map((t) => ({ id: t.key, title: t.title, closable: true, italic: t.ended }))}
            active={active ?? ''}
            onSelect={(key) => showTerminal(key)}
            onClose={closeTerminal}
            label={tr('Terminals', '终端')}
          />
        )}
        <IconButton icon="add" text={tr('New Terminal', '新建终端')} onClick={() => guard(newTerminal())} />
        <IconButton icon="chevronDown" text={tr('Choose a Shell', '选择命令解释器')} onClick={(e) => guard(menu(e.currentTarget))} />
      </div>
      {tabs.map((t) => (
        <div key={t.key} className="terms-pane" hidden={t.key !== active}>
          <TerminalHost pane={t.pane} active={shown && t.key === active} focus={focus} />
        </div>
      ))}
    </div>
  );
}
