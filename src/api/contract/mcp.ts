export interface McpCommands {
  /** 给 AI 客户端用的本机服务；关闭时 url 为空。 */
  'mcp.status': { args: Record<string, never>; result: { enabled: boolean; url: string | null; token: string; /** 本程序的路径，写进客户端的配置里。 */ command: string } };
  'mcp.enable': { args: { enabled: boolean }; result: null };
  /** 换一个口令，旧的立即失效。 */
  'mcp.resetToken': { args: Record<string, never>; result: null };
}
