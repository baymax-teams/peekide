/** 登记查找窗口、快速打开、跳到定义与浏览位置。 */
import { EditorView } from '@codemirror/view';
import { useMemo } from 'react';
import { registerActions } from '@/actions/registry';
import { currentFile } from '@/app/actions/git';
import { addFileExtension, addFileMenu } from '@/app/fileHooks';
import { tr } from '@/i18n';
import { provide } from '@/services';
import { compareFiles } from '@/features/diff/temporary';
import { saveAllDocuments } from '@/features/history/fileDocument';
import type { FileId } from '@/api/contract';
import { useProject } from '@/state/project';
import { registerToolWindow } from '@/state/toolWindows';
import { SearchView } from './SearchView';
import { StructureView, structurePopup } from './StructureView';
import { pickProjectFile, quickOpen } from './QuickOpen';
import { definitionLinks, goToDefinition, usagesAt } from './definition';
import { canNavigate, navigate, trackPlaces } from './nav';
import { trackRecent } from './recent';
import { giveSearch, initSearch, openSearch, takeSearch } from './store';

registerToolWindow({ id: 'search', title: () => tr('Find', '查找'), icon: 'twFind_20', menuIcon: 'search', edge: 'bottom', order: 20, shortcut: { mac: 'Mod+3', win: 'Alt+3' }, component: SearchView, detachable: { give: giveSearch, take: takeSearch } });

registerToolWindow({ id: 'structure', title: () => tr('Structure', '结构'), icon: 'twStructure_20', edge: 'left', order: 40, shortcut: { mac: 'Mod+7', win: 'Alt+7' }, component: StructureView });

const hasProject = () => !!useProject.getState().project;
/** 焦点所在的编辑器；从菜单执行时焦点已经还回去了。 */
const editor = () => {
  const el = document.activeElement?.closest<HTMLElement>('.cm-editor') ?? document.querySelector<HTMLElement>('[data-editor-active] .cm-editor');
  return el ? EditorView.findFromDOM(el) : null;
};
/** 选中的一小段文字作为查找内容。 */
const selected = () => {
  const s = editor()?.state;
  const t = s && s.sliceDoc(s.selection.main.from, s.selection.main.to);
  return t && t.length < 200 && !t.includes('\n') ? t : undefined;
};

registerActions(
  { id: 'search.text', text: () => tr('Find in Files…', '在文件中查找…'), icon: 'search', shortcut: { mac: 'Mod+Shift+F', win: 'Ctrl+Shift+F' }, isEnabled: hasProject, run: () => openSearch({ text: selected(), replace: false }) },
  { id: 'search.replace', text: () => tr('Replace in Files…', '在文件中替换…'), icon: 'replace', shortcut: { mac: 'Mod+Shift+R', win: 'Ctrl+Shift+R' }, isEnabled: hasProject, run: () => openSearch({ text: selected(), replace: true }) },
  { id: 'go.everywhere', text: () => tr('Search Everywhere…', '随处搜索…'), icon: 'search', description: () => tr('Double Shift', '连按两次 Shift'), isEnabled: hasProject, run: () => quickOpen('all') },
  { id: 'go.file', text: () => tr('Go to File…', '转到文件…'), shortcut: { mac: 'Mod+Shift+O', win: 'Ctrl+Shift+N' }, isEnabled: hasProject, run: () => quickOpen('files') },
  { id: 'go.symbol', text: () => tr('Go to Class or Method…', '转到类或方法…'), shortcut: { mac: 'Mod+O', win: 'Ctrl+N' }, isEnabled: hasProject, run: () => quickOpen('symbols') },
  { id: 'go.recent', text: () => tr('Recent Files…', '最近的文件…'), shortcut: { mac: 'Mod+E', win: 'Ctrl+E' }, isEnabled: hasProject, run: () => quickOpen('recent') },
  {
    id: 'go.definition', text: () => tr('Go to Definition', '跳到定义'), shortcut: { mac: 'Mod+B', win: 'Ctrl+B' }, isEnabled: () => !!currentFile() && !!editor(),
    run: () => {
      const f = currentFile();
      const v = editor();
      if (f && v) return goToDefinition(f, v);
    },
  },
  {
    id: 'go.usages', text: () => tr('Find Usages', '查找用法'), shortcut: { mac: 'Alt+F7', win: 'Alt+F7' }, isEnabled: () => !!currentFile() && !!editor(),
    run: () => {
      const f = currentFile();
      const v = editor();
      if (f && v) return usagesAt(f, v);
    },
  },
  { id: 'go.structure', text: () => tr('File Structure…', '文件结构…'), shortcut: { mac: 'Mod+F12', win: 'Ctrl+F12' }, isEnabled: () => !!currentFile(), run: structurePopup },
  { id: 'go.back', text: () => tr('Back', '后退'), icon: 'left', shortcut: { mac: 'Mod+Alt+Left', win: 'Ctrl+Alt+Left' }, isEnabled: () => canNavigate(-1), run: () => navigate(-1) },
  { id: 'go.forward', text: () => tr('Forward', '前进'), icon: 'right', shortcut: { mac: 'Mod+Alt+Right', win: 'Ctrl+Alt+Right' }, isEnabled: () => canNavigate(1), run: () => navigate(1) },
);
provide({ quickOpen });
addFileExtension(({ file, rev }) => useMemo(() => (rev ? null : definitionLinks({ root: file.root, path: file.path })), [file.root, file.path, rev]));
async function compareWith(file: FileId) {
  const f = { root: file.root, path: file.path };
  const other = await pickProjectFile(tr(`Compare “${f.path.split('/').pop()}” with:`, `“${f.path.split('/').pop()}”与哪个文件比较：`));
  if (!other) return;
  await saveAllDocuments();
  compareFiles(f, other);
}
registerActions({ id: 'file.compareWith', text: () => tr('Compare with File…', '与其他文件比较…'), icon: 'diff', isEnabled: () => !!currentFile(), run: () => compareWith(currentFile()!) });
addFileMenu(([f, ...more], where) => (f && !more.length && !f.isDirectory ? [{ text: tr('Compare with File…', '与其他文件比较…'), icon: 'diff', run: () => compareWith(f) }, where === 'tree' && '-'] : []));
addFileMenu((files, where) => {
  const [f] = files;
  if (where === 'editor') return ['go.definition', 'go.usages', '-'];
  return files.length === 1 && f.isDirectory ? [{ text: tr('Find in Directory…', '在此目录中查找…'), icon: 'search', run: () => openSearch({ dir: { root: f.root, path: f.path } }) }, '-'] : [];
});
trackRecent();
trackPlaces();
initSearch();
