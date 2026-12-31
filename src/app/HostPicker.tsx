/** 页面由别的程序提供时选择服务器上的目录与文件：只列出那个程序允许看的地方。 */
import { useEffect, useRef, useState } from 'react';
import { RpcError, toRpcError } from '@/api/client';
import { translateError } from '@/api/errorText';
import { host, hostLink } from '@/host';
import { tr } from '@/i18n';
import type { DialogProps } from '@/state/dialogs';
import { Button, Dialog, FileIcon, Icon, IconButton, Spinner, TextField } from '@/ui';
import { VirtualList, selectedRows, type RowSelection } from '@/ui/list';
import { baseName, displayPath, joinPath, splitPath, writtenPath } from './paths';
import './hostPicker.css';

interface Entry {
  name: string;
  path: string;
  directory: boolean;
}
interface Folder {
  /** 空串为最上层：列出全部可以进入的地方。 */
  path: string;
  parent: string | null;
  entries: Entry[];
}

async function read(path: string): Promise<Folder> {
  const r = await fetch(`${host!.base}/folders?path=${encodeURIComponent(path)}`, { cache: 'no-store' });
  const j = await r.json();
  if (j.err) throw new RpcError(j.err);
  return j.ok;
}

export interface HostPickerProps extends DialogProps<string> {
  title: string;
  message?: string;
  mode: 'directory' | 'file' | 'save';
  defaultPath?: string;
  extensions?: string[];
}

export function HostPicker({ close, title, message, mode, defaultPath, extensions }: HostPickerProps) {
  const [folder, setFolder] = useState<Folder | null>(null);
  const [typed, setTyped] = useState('');
  const [name, setName] = useState(mode === 'save' && defaultPath ? baseName(defaultPath) : '');
  const [error, setError] = useState('');
  const [selection, setSelection] = useState<RowSelection | undefined>();
  const turn = useRef(0);
  /** 列表还没回来时用户已经开始输入：回来以后不能盖掉。 */
  const edited = useRef(false);
  const fail = (e: unknown) => {
    const { message } = toRpcError(e);
    setError(tr(message, translateError(message) ?? message));
  };
  const go = async (path: string, quiet = false) => {
    const mine = ++turn.current;
    edited.current = false;
    try {
      const f = await read(path);
      if (mine !== turn.current) return;
      setFolder(f);
      if (!edited.current) setTyped(displayPath(f.path));
      setSelection(undefined);
      setError('');
    } catch (e) {
      if (mine !== turn.current) return;
      // 记住的可能是文件，也可能已经不在；从最近的上一级或者从头列起，不必报错。
      if (quiet) return go(toRpcError(e).code === 'notFolder' ? splitPath(path).parent : '', path !== '');
      fail(e);
    }
  };
  useEffect(() => void go(mode === 'save' && defaultPath ? splitPath(defaultPath).parent : (defaultPath ?? ''), true), []);

  const { grant, places } = hostLink();
  /** 刚放开的只有一个时直接进去，多半就是要打开它。 */
  const more = async () => {
    try {
      const l = await grant!();
      if (l.length) await go(l.length === 1 ? l[0] : '');
    } catch (e) {
      fail(e);
    }
  };

  const rows = (folder?.entries ?? []).filter((e) => e.directory || (mode !== 'directory' && (!extensions?.length || extensions.some((x) => e.name.toLowerCase().endsWith(`.${x.toLowerCase()}`)))));
  const chosen = selection ? rows[selectedRows(selection)[0]] : undefined;
  /** 输入了路径又没按回车：以输入的为准，能不能用由后端判断。 */
  const written = writtenPath(typed, folder?.path);
  const result = written && mode !== 'save' ? written : mode === 'directory' ? (chosen?.path ?? folder?.path) : mode === 'file' ? (chosen && !chosen.directory ? chosen.path : '') : folder?.path && name.trim() && !/[\\/]/.test(name) ? joinPath(folder.path, name.trim()) : '';
  /** 输入路径后按回车：要选目录就选它，要选文件时目录则进去接着找。 */
  const enter = async () => {
    if (!written) return result && close(result);
    if (mode === 'save') return go(written);
    try {
      await read(written);
      if (mode === 'directory') close(written);
      else await go(written);
    } catch (e) {
      if (mode === 'file' && toRpcError(e).code === 'notFolder') close(written);
      else fail(e);
    }
  };
  return (
    <Dialog title={title} width={560} height={460} sizeKey="hostPicker" onOk={() => result && close(result)} okText={mode === 'save' ? tr('Save', '保存') : tr('Select', '选择')} okDisabled={!result}>
      <div className="hostpick">
        {message && <div className="hostpick-message">{message}</div>}
        <div className="hostpick-bar">
          <IconButton icon="up" text={tr('Parent Folder', '上级目录')} disabled={!folder || folder.parent === null} onClick={() => void go(folder!.parent!)} />
          <TextField value={typed} onChange={(v) => ((edited.current = true), setTyped(v))} mono placeholder={places ?? (grant ? tr('Authorized folders', '已授权的目录') : tr('Workspaces', '工作区'))} aria-label={tr('Folder', '目录')} error={error || undefined} onEnter={() => void enter()} data-no-autofocus style={{ flex: 1 }} />
          {grant && <Button onClick={() => void more()}>{tr('Authorize a Folder…', '授权目录…')}</Button>}
        </div>
        {!folder ? <div className="hostpick-list hostpick-wait"><Spinner /></div> : (
          <VirtualList<Entry>
            key={folder.path}
            className="hostpick-list"
            source={rows}
            multi={false}
            selection={selection}
            onSelectionChange={(s) => {
              setSelection(s);
              const e = rows[selectedRows(s)[0]];
              if (mode === 'save' && e && !e.directory) setName(e.name);
            }}
            onActivate={(i) => (rows[i].directory ? void go(rows[i].path) : mode === 'file' && close(rows[i].path))}
            speedSearchText={(i) => rows[i].name}
            ariaLabel={title}
            empty={grant && !folder.path ? tr('No folder has been authorized yet', '还没有授权的目录') : tr('Nothing here', '这里是空的')}
            renderRow={(e) => e && (
              <div className="vl-content hostpick-row">
                {e.directory ? <Icon name="folder" /> : <FileIcon path={e.name} />}
                <span className="ellipsis">{e.name}</span>
                {!folder.path && <span className="secondary ellipsis">{displayPath(e.path)}</span>}
              </div>
            )}
          />
        )}
        {mode === 'save' && <TextField value={name} onChange={setName} aria-label={tr('File name', '文件名')} placeholder={tr('File name', '文件名')} data-autofocus />}
      </div>
    </Dialog>
  );
}
