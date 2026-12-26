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
}

/** 命令行里的写法；口令只含字母数字，不需要转义。 */
export const claudeCommand = (s: Status) => `claude mcp add --transport http slimstudio ${s.url} --header "Authorization: Bearer ${s.token}"`;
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
      <Checkbox checked={s.enabled} disabled={busy} onChange={(enabled) => void act(() => rpc('mcp.enable', { enabled }))} comment={tr('AI clients on this computer that have the token can start and stop your saved run configurations, read their output, see uncommitted changes, read your review comments and search the open projects. They cannot run other commands or write files.', '本机上持有口令的 AI 客户端可以启停你保存的运行配置、读取输出、查看未提交的改动、读取你写的审查意见、搜索打开的项目；不能执行其他命令，也不能写文件。')}>
        {tr('Let AI clients use SlimStudio (MCP server)', '允许 AI 客户端使用 SlimStudio（MCP 服务）')}
      </Checkbox>
      {s.enabled && (
        <>
          <div className="mcp-url">{tr('Address:', '地址：')} <code className="selectable">{s.url}</code> <span className="secondary">{tr('this computer only', '仅本机可访问')}</span></div>
          {snippet('Claude Code', claudeCommand(s))}
          {snippet(tr('Other clients (JSON)', '其他客户端（JSON）'), jsonConfig(s))}
          <div className="set-comment">{tr('The token is hidden above and included when you copy. Anyone who has it can use the server.', '上面隐藏了口令，复制时会带上。拿到口令的程序都能使用这个服务。')}</div>
          <Button
            disabled={busy}
            onClick={async () => {
              if (await confirm({ title: tr('Change Token', '更换口令'), message: tr('Clients that use the current token stop working until you update them.', '正在使用当前口令的客户端会失效，需要重新配置。'), okText: tr('Change', '更换') })) void act(() => rpc('mcp.resetToken', {}));
            }}
          >
            {tr('Change Token…', '更换口令…')}
          </Button>
        </>
      )}
    </div>
  );
}
