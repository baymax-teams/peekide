import { registerActions } from '@/actions/registry';
import { tr } from '@/i18n';
import { useProject } from '@/state/project';
import { registerToolWindow } from '@/state/toolWindows';
import { provide } from '@/services';
import { TerminalView } from './TerminalView';
import { giveTerminals, initTerminals, newTerminal, takeTerminals } from './store';

registerToolWindow({ id: 'terminal', title: () => tr('Terminal', '终端'), icon: 'twTerminal_20', menuIcon: 'terminal', edge: 'bottom', order: 30, shortcut: { mac: 'Alt+F12', win: 'Alt+F12' }, component: TerminalView, detachable: { give: giveTerminals, take: takeTerminals } });
registerActions({ id: 'terminal.new', text: () => tr('New Terminal', '新建终端'), icon: 'terminal', isEnabled: () => !!useProject.getState().project, run: () => newTerminal() });
provide({ openTerminal: (cwd) => void newTerminal({ cwd }) });
initTerminals();
