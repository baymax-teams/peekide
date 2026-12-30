import type { ProjectId } from './common';

export interface TerminalShell {
  id: string;
  name: string;
  program: string;
  args: string[];
}

export interface TerminalCommands {
  /** 本机可用的命令解释器，推荐的在前。 */
  'terminal.shells': { args: Record<string, never>; result: TerminalShell[] };
  /** shell 缺省或已不存在时用第一个。项目关闭时其终端一并结束。 */
  'terminal.open': { args: { project?: ProjectId; cwd: string; shell?: string; cols: number; rows: number }; result: { id: string; shell: TerminalShell } };
  /** 长轮询：有新输出、程序结束或约 25 秒后返回。ended 之后 exit 为退出代码，被终止时可能没有。终端已关闭时 code=notFound。 */
  'terminal.read': { args: { id: string; from: number }; result: { chunks: { text: string }[]; next: number; end: number; truncated?: boolean; ended: boolean; exit: number | null } };
  'terminal.write': { args: { id: string; data: string }; result: null };
  'terminal.resize': { args: { id: string; cols: number; rows: number }; result: null };
  /** 结束里面的全部程序。 */
  /** 结束一个项目的全部终端。 */
  'terminal.closeAll': { args: { project: ProjectId }; result: null };
  /** 项目还开着的终端，按打开的先后。 */
  'terminal.list': { args: { project: ProjectId }; result: { id: string; cwd: string; shell: string; name: string }[] };
  'terminal.close': { args: { id: string }; result: null };
}
