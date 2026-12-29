/** 从其他 IDE 导入：列出本机各个 IDE 打开过的项目，挑一个打开，并把那边配好的设置带过来。 */
import { useEffect, useMemo, useState } from 'react';
import { rpc } from '@/api/client';
import type { IdeProject } from '@/api/contract';
import { Avatar } from '@/app/Avatar';
import { assignColors } from '@/app/projectIdentity';
import { displayPath } from '@/app/paths';
import { formatDateTime } from '@/features/review/time';
import { tr } from '@/i18n';
import type { DialogProps } from '@/state/dialogs';
import { openDialog } from '@/state/dialogs';
import { notifyError } from '@/state/notifications';
import { useUiState } from '@/state/settings';
import { Checkbox, Dialog, Highlighted, SearchField, Spinner, cx, match } from '@/ui';
import { VirtualList, selectedRows } from '@/ui/list';
import type { RowSelection } from '@/ui/list';
import { openFromIde } from './store';
import './ide.css';

function ImportProjects({ close }: DialogProps<{ path: string; settings: boolean }>) {
  const [items, setItems] = useState<IdeProject[] | null>(null);
  const [query, setQuery] = useState('');
  const [selection, setSelection] = useState<RowSelection | undefined>();
  const [settings, setSettings] = useUiState('ide.bringSettings', true);
  useEffect(() => {
    rpc('ide.projects', {}).then(
      (v) => (assignColors(v.map((p) => p.path)), setItems(v)),
      (e) => (setItems([]), notifyError(tr('Cannot Read the Projects', '无法读取项目列表'), e)),
    );
  }, []);
  const shown = useMemo(() => {
    const q = query.trim();
    return (items ?? []).filter((p) => !q || match(q, p.name) || match(q, displayPath(p.path)));
  }, [items, query]);
  const picked = selection ? shown[selectedRows(selection)[0]] : undefined;
  const choice = picked ?? (query.trim() ? shown.find((p) => p.exists) : undefined);
  const open = (p?: IdeProject) => p?.exists && close({ path: p.path, settings });
  return (
    <Dialog
      title={tr('Import from Another IDE', '从其他 IDE 导入')} width={640} height={520} sizeKey="ideImport" okText={tr('Open', '打开')} okDisabled={!choice?.exists} onOk={() => open(choice)}
      footerLeft={<Checkbox checked={settings} onChange={setSettings}>{tr('Bring its SDKs, Maven settings and run configurations', '带上它的 SDK、Maven 设置和运行配置')}</Checkbox>}
    >
      <div className="ide-import">
        <SearchField value={query} onChange={setQuery} placeholder={tr('Search projects', '搜索项目')} autoFocus onEnter={() => open(choice)} />
        {!items ? <div className="ide-wait"><Spinner /></div> : (
          <VirtualList<IdeProject>
            className="ide-list" source={shown} rowHeight={44} multi={false} selection={selection} onSelectionChange={setSelection} onActivate={(i) => open(shown[i])} ariaLabel={tr('Projects', '项目')}
            empty={items.length ? tr('Nothing found', '没有匹配的项目') : tr('No projects of other IDEs were found on this computer', '这台电脑上没有找到其他 IDE 打开过的项目')}
            renderRow={(p) => p && (
              <div className={cx('vl-content', 'ide-row', !p.exists && 'missing')}>
                <Avatar path={p.path} name={p.name} size={24} />
                <div className="ide-text">
                  <div className="ellipsis"><Highlighted text={p.name} ranges={match(query, p.name)?.ranges} /></div>
                  <div className="ide-path ellipsis"><Highlighted text={displayPath(p.path)} ranges={match(query, displayPath(p.path))?.ranges} />{!p.exists && ` ${tr('(unavailable)', '（不可用）')}`}</div>
                </div>
                <div className="ide-from">
                  <div>{p.ide}</div>
                  <div className="ide-path">{p.opened > 0 && formatDateTime(p.opened)}</div>
                </div>
              </div>
            )}
          />
        )}
      </div>
    </Dialog>
  );
}

export async function importProjects() {
  const r = await openDialog(ImportProjects, {});
  if (r) await openFromIde(r.path, r.settings);
}
