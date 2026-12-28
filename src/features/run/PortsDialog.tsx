/** 查看哪些程序占着哪些端口，可以结束它们。 */
import { useEffect, useMemo, useState } from 'react';
import { rpc } from '@/api/client';
import type { PortListener } from '@/api/contract';
import { without } from '@/host';
import { tr } from '@/i18n';
import { services } from '@/services';
import { openDialog } from '@/state/dialogs';
import { notifyError } from '@/state/notifications';
import { Button, Dialog, SearchField, Spinner, confirm, openMenuAt } from '@/ui';
import { useRuns } from './store';
import { ownerText } from './text';
import './run.css';

const nameOf = (p: string) => p.split(/[\\/]/).pop() ?? '';

/** 纯数字按端口开头匹配（80 也找得到 8080），其余在程序名、进程号里找。 */
export function matchPorts(list: readonly PortListener[], query: string): PortListener[] {
  const q = query.trim().toLowerCase();
  if (!q) return [...list];
  return list.filter((l) => (/^\d+$/.test(q) ? String(l.port).startsWith(q) || String(l.pid) === q : nameOf(l.program).toLowerCase().includes(q)));
}
/** 同一程序在 IPv4、IPv6 上各监听一次，合成一行。 */
export function mergePorts(list: readonly PortListener[]): (PortListener & { addresses: string[] })[] {
  const by = new Map<string, PortListener & { addresses: string[] }>();
  for (const l of list) {
    const k = `${l.port}:${l.pid}`;
    const old = by.get(k);
    if (old) old.addresses.push(l.address);
    else by.set(k, { ...l, addresses: [l.address] });
  }
  return [...by.values()].sort((a, b) => a.port - b.port || a.pid - b.pid);
}

function PortsDialog({ query: first = '' }: { query?: string; close: () => void }) {
  const [list, setList] = useState<PortListener[] | null>(null);
  const [query, setQuery] = useState(first);
  const sessions = useRuns((s) => s.sessions);
  const load = () => rpc('ports.list', {}).then(setList, (e) => (setList([]), notifyError(tr('Cannot List Ports', '无法读取端口'), e)));
  useEffect(() => void load(), []);
  const shown = useMemo(() => mergePorts(matchPorts(list ?? [], query)), [list, query]);
  const end = async (l: PortListener) => {
    if (!(await confirm({ title: tr('End Process', '结束进程'), message: tr(`End ${ownerText(l)}, which is using port ${l.port}? Unsaved data in it will be lost.\n\n${l.program}`, `结束占用 ${l.port} 端口的 ${ownerText(l)}？其中没有保存的数据会丢失。\n\n${l.program}`), type: 'warning', danger: true, okText: tr('End It', '结束') }))) return;
    await rpc('ports.kill', { port: l.port, pid: l.pid }).catch((e) => notifyError(tr('Cannot End the Process', '无法结束进程'), e));
    await load();
  };
  return (
    <Dialog title={tr('Ports in Use', '端口占用')} width={680} height={480} sizeKey="run.ports" noPadding>
      <div className="ports">
        <div className="ports-bar">
          <SearchField value={query} onChange={setQuery} width={260} autoFocus placeholder={tr('Port or program name', '端口或程序名')} />
          <span className="secondary">{list ? tr(`${shown.length} ports`, `${shown.length} 个端口`) : ''}</span>
          <span className="tw-spacer" />
          <Button onClick={() => void load()}>{tr('Refresh', '刷新')}</Button>
        </div>
        <div className="ports-list">
          {!list ? <Spinner /> : shown.map((l) => {
            const own = sessions.find((s) => s.pid === l.pid && s.phase !== 'exited');
            return (
              <div key={`${l.port}:${l.pid}`} className="ports-row" onContextMenu={(e) => { e.preventDefault(); openMenuAt({ left: e.clientX, right: e.clientX, top: e.clientY, bottom: e.clientY }, [{ text: tr('Copy Program Path', '复制程序路径'), icon: 'copy', disabled: !l.program, run: () => services.copyToClipboard(l.program) }]); }}>
                <b className="mono">{l.port}</b>
                <span className="ellipsis" title={l.program}>{own ? tr(`${own.name} (started here)`, `${own.name}（由本应用启动）`) : nameOf(l.program) || tr('Unknown program', '未知程序')}</span>
                <span className="secondary">PID {l.pid}</span>
                <span className="secondary ellipsis" title={l.addresses.join(', ')}>{l.addresses.some((a) => a === '0.0.0.0' || a === '::') ? tr('all interfaces', '所有网卡') : tr('this computer only', '仅本机')}</span>
                {!without('desktop') && <Button onClick={() => void end(l)}>{tr('End…', '结束…')}</Button>}
              </div>
            );
          })}
          {list && !shown.length && <div className="secondary ports-none">{/^\d+$/.test(query.trim()) ? tr(`Port ${query.trim()} is free`, `${query.trim()} 端口没有被占用`) : tr('Nothing found', '没有找到')}</div>}
        </div>
      </div>
    </Dialog>
  );
}
export const showPorts = (query?: string) => openDialog(PortsDialog, { query });
