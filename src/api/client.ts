/**
 * 与后端通信的唯一出口。桌面应用里走 Tauri invoke；浏览器开发/测试时走本地 devserver。
 * 浏览器模式的地址与令牌来自 URL：?dev=4517&token=xxx
 */
import { host } from '@/host';
import { tr } from '@/i18n';
import type { CommandName, Commands, EventName, Events } from './contract';

export interface RpcErrorShape {
  code: string;
  message: string;
  details?: any;
}

export class RpcError extends Error {
  code: string;
  details?: any;
  constructor(e: RpcErrorShape) {
    super(e.message);
    this.name = 'RpcError';
    this.code = e.code;
    this.details = e.details;
  }
  get canceled() {
    return this.code === 'canceled';
  }
}

export function toRpcError(e: unknown): RpcError {
  if (e instanceof RpcError) return e;
  if (e && typeof e === 'object' && 'code' in e && 'message' in e) return new RpcError(e as RpcErrorShape);
  return new RpcError({ code: 'internal', message: e instanceof Error ? e.message : String(e) });
}

export const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

interface Transport {
  call(cmd: string, args: unknown): Promise<any>;
  subscribe(cb: (name: string, payload: any) => void): void;
}

function tauriTransport(): Transport {
  return {
    async call(cmd, args) {
      const { invoke } = await import('@tauri-apps/api/core');
      return invoke('rpc', { cmd, args });
    },
    subscribe(cb) {
      void import('@tauri-apps/api/event').then(({ listen }) =>
        listen<{ name: string; payload: any }>('app-event', (e) => cb(e.payload.name, e.payload.payload)),
      );
    },
  };
}

function devTransport(): Transport {
  const q = new URLSearchParams(window.location.search);
  const base = `http://127.0.0.1:${q.get('dev') ?? '4517'}`;
  const token = q.get('token') ?? '';
  return {
    async call(cmd, args) {
      const r = await fetch(`${base}/rpc`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'x-token': token },
        body: JSON.stringify({ cmd, args }),
      });
      if (!r.ok) throw new RpcError({ code: 'transport', message: `HTTP ${r.status}` });
      const j = await r.json();
      if ('err' in j) throw new RpcError(j.err);
      return j.ok;
    },
    subscribe(cb) {
      const es = new EventSource(`${base}/events?token=${encodeURIComponent(token)}`);
      es.onmessage = (m) => {
        const e = JSON.parse(m.data);
        cb(e.name, e.payload);
      };
    },
  };
}

const noAnswer = (status?: number) =>
  new RpcError({
    code: 'transport',
    message:
      status === 401 ? tr('You are signed out. Sign in again, then reload the page', '登录已失效，请重新登录后刷新页面')
      : status === 403 ? tr('You are not allowed to use this', '没有使用权限')
      : tr('The server does not answer. This page goes on as soon as it is back', '服务器没有回应，恢复后页面会自动继续'),
  });

/** 见 {@link host}。 */
function hostTransport(base: string): Transport {
  return {
    async call(cmd, args) {
      const r = await fetch(`${base}/rpc`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-slimstudio': '1' }, body: JSON.stringify({ cmd, args }) }).catch(() => null);
      const j = await r?.json().catch(() => null);
      if (!j || (!r!.ok && r!.status !== 400)) throw noAnswer(r?.status);
      if ('err' in j) throw new RpcError(j.err);
      return j.ok;
    },
    subscribe(cb) {
      let server: string | undefined;
      const open = () => {
        const es = new EventSource(`${base}/events`);
        es.onmessage = (m) => {
          const e = JSON.parse(m.data);
          if (e.name !== 'server.hello') return cb(e.name, e.payload);
          // 后端重新启动过：项目、运行中的程序都要从头连上，页面留着的编号已经没有意义。
          if (server && server !== e.payload.id) void saveFirst().finally(() => window.location.reload());
          server = e.payload.id;
        };
        // 连接被拒绝时浏览器会自己重试；收到错误状态则不会，要由这里再试。
        es.onerror = () => es.readyState === EventSource.CLOSED && setTimeout(open, 3000);
      };
      open();
    },
  };
}

let transport: Transport | null = null;
const listeners = new Map<string, Set<(p: any) => void>>();

function getTransport(): Transport {
  if (!transport) {
    transport = isTauri ? tauriTransport() : host ? hostTransport(host.base) : devTransport();
    transport.subscribe((name, payload) => listeners.get(name)?.forEach((l) => l(payload)));
  }
  return transport;
}

/** 测试用：替换传输层。 */
export function setTransport(t: Transport) {
  transport = t;
  t.subscribe((name, payload) => listeners.get(name)?.forEach((l) => l(payload)));
}

/** 会读取或改写工作区文件的命令。 */
const WORKTREE = /^(branch\.(checkout|rollbackCheckout)|changes\.rollback|commit\.run|merge\.start|patch\.(apply|create|save)|pick\.start|rebase\.(start|runInteractive)|revert\.start|review\.(start|changes)|rewrite\.(applyChanges|drop|getFromRevision|reset|reword|squash|splitChanges|undoCommit)|shelf\.(create|unshelve)|stage\.(add|commit|revert)|stash\.(apply|branch|push)|sync\.(pull|update|updateBranch))$/;
let beforeWorktree: (() => Promise<unknown>) | null = null;
/** 登记这些命令之前要做的事：把编辑器里还没保存的内容写下去，否则会被检出覆盖，或者没被提交进去。 */
export const onBeforeWorktree = (f: () => Promise<unknown>) => void (beforeWorktree = f);

const saveFirst = async () => void (await Promise.race([beforeWorktree?.().catch(() => {}), new Promise((r) => setTimeout(r, 5000))]));

/** 调用后端命令。失败时抛出 {@link RpcError}。 */
export async function rpc<K extends CommandName>(cmd: K, args: Commands[K]['args']): Promise<Commands[K]['result']> {
  // 保存要等仓库锁，别的操作占着时不能无限等下去。
  if (beforeWorktree && WORKTREE.test(cmd)) await Promise.race([beforeWorktree().catch(() => {}), new Promise((r) => setTimeout(r, 5000))]);
  try {
    return await getTransport().call(cmd, args ?? {});
  } catch (e) {
    throw toRpcError(e);
  }
}

/** 订阅后端事件，返回取消订阅函数。 */
export function on<K extends EventName>(name: K, cb: (payload: Events[K]) => void): () => void {
  getTransport();
  let set = listeners.get(name);
  if (!set) listeners.set(name, (set = new Set()));
  set.add(cb);
  return () => set.delete(cb);
}
