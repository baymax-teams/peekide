import { expect, it } from 'vitest';
import { addCommand, commandConfig, jsonConfig } from './McpPage';

it('给客户端的配置', () => {
  const s = { enabled: true, url: 'http://127.0.0.1:47610/mcp', token: 'abc', command: 'C:\\Peek IDE\\peekide.exe' };
  expect(addCommand('claude', s)).toBe('claude mcp add peekide -- "C:\\Peek IDE\\peekide.exe" mcp');
  expect(JSON.parse(commandConfig(s)).mcpServers.peekide).toEqual({ command: s.command, args: ['mcp'] });
  expect(commandConfig(s)).not.toContain('abc');
  expect(JSON.parse(jsonConfig(s)).mcpServers.peekide.headers.Authorization).toBe('Bearer abc');
});
