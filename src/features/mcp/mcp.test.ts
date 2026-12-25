import { expect, it } from 'vitest';
import { claudeCommand, jsonConfig } from './McpPage';

it('给客户端的配置带上地址与口令', () => {
  const s = { enabled: true, url: 'http://127.0.0.1:47610/mcp', token: 'abc' };
  expect(claudeCommand(s)).toBe('claude mcp add --transport http slimstudio http://127.0.0.1:47610/mcp --header "Authorization: Bearer abc"');
  expect(JSON.parse(jsonConfig(s)).mcpServers.slimstudio.headers.Authorization).toBe('Bearer abc');
});
