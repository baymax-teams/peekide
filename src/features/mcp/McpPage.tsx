/** 设置页：让 AI 客户端通过 MCP 使用本应用。 */
import { useEffect, useState } from 'react';
import { rpc } from '@/api/client';
import { tr } from '@/i18n';
import { services } from '@/services';
import { notifyError } from '@/state/notifications';
import { Button, Checkbox, Spinner, confirm } from '@/ui';
import './mcp.css';

interface Status {
  enabled: boolean;
  url: string | null;
  token: string;
  /** 本程序的路径。 */
  command: string;
}

/** 由客户端启动 `slimstudio mcp`：不含端口与口令，换了也不用改。写完整路径，不依赖 PATH。 */
export const addCommand = (client: 'claude' | 'codex', s: Status) => `${client} mcp add slimstudio -- "${s.command}" mcp`;
export const commandConfig = (s: Status) => JSON.stringify({ mcpServers: { slimstudio: { command: s.command, args: ['mcp'] } } }, null, 2);
/** 只会用地址连接的客户端。 */
export const jsonConfig = (s: Status) => JSON.stringify({ mcpServers: { slimstudio: { type: 'http', url: s.url, headers: { Authorization: `Bearer ${s.token}` } } } }, null, 2);
const hidden = (t: string, token: string) => t.replace(token, '•'.repeat(12));

export function McpPage() {
  const [s, setS] = useState<Status | null>(null);
  const [busy, setBusy] = useState(false);
  const load = () => rpc('mcp.status', {}).then(setS, (e) => notifyError(tr('AI Access', 'AI 接入'), e));
  useEffect(() => void load(), []);
  const act = async (f: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      notifyError(tr('AI Access', 'AI 接入'), e);
    }
    await load();
    setBusy(false);
  };
  if (!s) return <Spinner />;
  const snippet = (title: string, text: string) => (
    <div className="mcp-snippet">
      <div className="mcp-head"><span>{title}</span><Button onClick={() => void services.copyToClipboard(text)}>{tr('Copy', '复制')}</Button></div>
      <pre className="mono">{hidden(text, s.token)}</pre>
    </div>
  );
  return (
    <div className="mcp">
      <Checkbox checked={s.enabled} disabled={busy} onChange={(enabled) => void act(() => rpc('mcp.enable', { enabled }))} comment={tr('AI clients on this computer can start and stop your saved run configurations, read their output, see uncommitted changes, read your review comments, search the open projects, and show you a file or their changes here. They cannot run other commands or write files.', '本机上的 AI 客户端可以启停你保存的运行配置、读取输出、查看未提交的改动、读取你写的审查意见、搜索打开的项目，以及把文件或它的改动显示给你看；不能执行其他命令，也不能写文件。')}>
        {tr('Let AI clients use SlimStudio (MCP server)', '允许 AI 客户端使用 SlimStudio（MCP 服务）')}
      </Checkbox>
      {s.enabled && (
        <>
          {snippet('Claude Code', addCommand('claude', s))}
          {snippet('Codex', addCommand('codex', s))}
          {snippet(tr('Other clients (JSON)', '其他客户端（JSON）'), commandConfig(s))}
          <div className="mcp-url">{tr('Clients that can only connect to an address:', '只能用地址连接的客户端：')} <code className="selectable mono">{s.url}</code> <span className="secondary">{tr('this computer only', '仅本机可访问')}</span></div>
          {snippet(tr('By address (JSON)', '用地址连接（JSON）'), jsonConfig(s))}
          <div className="set-comment">{tr('Only the last one needs the token. It is hidden above and included when you copy. Anyone who has it can use the server.', '只有最后一种要用口令，上面隐藏了，复制时会带上。拿到口令的程序都能使用这个服务。')}</div>
          <Button
            disabled={busy}
            onClick={async () => {
              if (await confirm({ title: tr('Change Token', '更换口令'), message: tr('Clients connected by address stop working until you update them.', '用地址连接的客户端会失效，需要重新配置。'), okText: tr('Change', '更换') })) void act(() => rpc('mcp.resetToken', {}));
            }}
          >
            {tr('Change Token…', '更换口令…')}
          </Button>
        </>
      )}
    </div>
  );
}
