import { registerActions } from '@/actions/registry';
import { currentFile } from '@/app/actions/git';
import { addFileMenu } from '@/app/fileHooks';
import { tr } from '@/i18n';
import { openLocalHistory } from './LocalHistory';

const text = () => tr('Local History', '本地历史');
registerActions({ id: 'file.localHistory', text, icon: 'searchHistory', isEnabled: () => !!currentFile(), run: () => openLocalHistory(currentFile()!, false) });
addFileMenu(([f, ...more], where) => (more.length || !f ? [] : [{ text: text(), icon: 'searchHistory', run: () => openLocalHistory(f, !!f.isDirectory) }, where === 'tree' && '-']));
