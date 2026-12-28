import { expect, it } from 'vitest';
import { addCommand, commandConfig, jsonConfig } from './McpPage';

it('给客户端的配置', () => {
  const s = { enabled: true, url: 'http://127.0.0.1:47610/mcp', token: 'abc', command: 'C:\\Slim Studio\\slimstudio.exe' };
  expect(addCommand('claude', s)).toBe('claude mcp add slimstudio -- "C:\\Slim Studio\\slimstudio.exe" mcp');
  expect(JSON.parse(commandConfig(s)).mcpServers.slimstudio).toEqual({ command: s.command, args: ['mcp'] });
  expect(commandConfig(s)).not.toContain('abc');
  expect(JSON.parse(jsonConfig(s)).mcpServers.slimstudio.headers.Authorization).toBe('Bearer abc');
});
