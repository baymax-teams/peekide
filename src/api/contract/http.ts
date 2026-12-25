import type { FileId } from './changes';
import type { ProjectId, TaskArg } from './common';

export interface HttpResponse {
  status: number;
  reason: string;
  version: string;
  headers: [string, string][];
  /** 毫秒。 */
  time: number;
  size: number;
  /** 重定向之后的最终地址。 */
  url: string;
  method: string;
  /** 二进制或过大时没有，只存在 file 里。 */
  text?: string;
  file: string;
}
interface HttpArgs {
  project: ProjectId;
  file: FileId;
  /** 编辑器里现在的内容。 */
  text: string;
  /** 请求所在的任意一行，0 起。 */
  line: number;
  env?: string;
  insecure?: boolean;
}

export interface HttpCommands {
  /** `.http` 文件里的请求，以及 http-client.env.json 里定义的环境。 */
  'http.requests': { args: { project: ProjectId; file: FileId; text: string }; result: { requests: { line: number; name: string; method: string }[]; environments: string[] } };
  /** 用系统的 curl 发送。错误码 undefinedVariable（details.names）、requestFailed、noCurl、bodyFile、envFile。 */
  'http.send': { args: HttpArgs & TaskArg; result: HttpResponse };
  /** 等价的 curl 命令。 */
  'http.curl': { args: HttpArgs; result: string };
}
