export * from './common';
export * from './app';
export * from './repo';
export * from './changes';
export * from './log';
export * from './debug';
export * from './diff';
export * from './ext';
export * from './files';
export * from './branch';
export * from './http';
export * from './ide';
export * from './lang';
export * from './local';
export * from './maven';
export * from './mcp';
export * from './run';
export * from './search';
export * from './sdk';
export * from './sync';
export * from './review';
export * from './rewrite';
export * from './terminal';
export * from './tools';

import type { AppCommands, AppEvents } from './app';
import type { BranchCommands } from './branch';
import type { ChangesCommands, ChangesEvents } from './changes';
import type { DebugCommands, DebugEvents } from './debug';
import type { DiffCommands } from './diff';
import type { ExtCommands } from './ext';
import type { FilesCommands, FilesEvents } from './files';
import type { LogCommands, LogEvents } from './log';
import type { HttpCommands } from './http';
import type { IdeCommands } from './ide';
import type { LangCommands, LangEvents } from './lang';
import type { LocalCommands } from './local';
import type { MavenCommands } from './maven';
import type { McpCommands } from './mcp';
import type { RepoCommands, RepoEvents } from './repo';
import type { ReviewCommands, ReviewEvents } from './review';
import type { RewriteCommands } from './rewrite';
import type { RunCommands, RunEvents } from './run';
import type { SearchCommands } from './search';
import type { SdkCommands, SdkEvents } from './sdk';
import type { SyncCommands } from './sync';
import type { TerminalCommands } from './terminal';
import type { ToolsCommands, ToolsEvents } from './tools';

export interface Commands
  extends AppCommands,
    RepoCommands,
    ChangesCommands,
    HttpCommands,
    IdeCommands,
    LangCommands,
    LocalCommands,
    LogCommands,
    MavenCommands,
    McpCommands,
    DebugCommands,
    DiffCommands,
    ExtCommands,
    FilesCommands,
    BranchCommands,
    RunCommands,
    SearchCommands,
    SdkCommands,
    SyncCommands,
    ReviewCommands,
    RewriteCommands,
    TerminalCommands,
    ToolsCommands {}
export type CommandName = keyof Commands;

export interface Events extends AppEvents, RepoEvents, ChangesEvents, DebugEvents, FilesEvents, LangEvents, LogEvents, ReviewEvents, RunEvents, SdkEvents, ToolsEvents {
  /** 只在由别的程序提供页面时：页面跟不上，有事件没收到。 */
  'server.missed': null;
}
export type EventName = keyof Events;
