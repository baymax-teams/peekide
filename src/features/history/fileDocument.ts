/** 工作区文件的可编辑文档：自动保存、跟随外部改动。切换标签不丢内容，因此状态放在组件之外。 */
import { create } from 'zustand';
import type { StoreApi, UseBoundStore } from 'zustand';
import { on, rpc, toRpcError } from '@/api/client';
import type { ContentPayload, FileId } from '@/api/contract';
import { tr } from '@/i18n';
import { fileKey } from '@/state/changes';
import { notify, notifyError, removeNotification } from '@/state/notifications';
import { confirm } from '@/ui';
import { fileName } from './format';

export interface DocState {
  /** 磁盘上最近一次读到或写入的内容；null 为尚未载入。 */
  disk: ContentPayload | null;
  text: string;
  error: { code: string; message: string } | null;
  /** 有未保存的编辑时文件又被外部改动：新的磁盘内容。 */
  conflict: ContentPayload | null;
  /** 磁盘内容重新载入的次数，与 text 一起决定何时重算差异。 */
  loads: number;
}

const IDLE_SAVE = 15_000;
/** 连不上服务器时的提示，存成功后撤掉。 */
const unsaved = (file: FileId) => `unsaved:${fileKey(file)}`;

export const isDirty = (s: DocState) => !!s.disk && s.text !== s.disk.text;
export const isEditable = (p: ContentPayload) => p.exists && !p.binary && !p.tooLarge && !p.lossy && !p.submoduleCommit && !p.isSymlink;

/** 变化的路径里有没有这个文件：可能是它自己，也可能是它所在的目录。大小写、组合字符的写法可能与打开时不同。 */
export function touches(paths: readonly string[] | null | undefined, path: string): boolean {
  if (!paths) return true;
  const plain = (p: string) => p.normalize('NFC').toLowerCase();
  const own = plain(path);
  return paths.some((p) => own === plain(p) || own.startsWith(`${plain(p).replace(/\/$/, '')}/`));
}

export class FileDocument {
  readonly use: UseBoundStore<StoreApi<DocState>> = create<DocState>(() => ({ disk: null, text: '', error: null, conflict: null, loads: 0 }));
  private saving: Promise<boolean> | null = null;
  private idle: ReturnType<typeof setTimeout> | undefined;
  private refresh: ReturnType<typeof setTimeout> | undefined;
  /** 自动保存失败过的文本；同样的内容不反复弹错误。 */
  private failed: string | null = null;
  /** 已经提示过连不上服务器。 */
  private told = false;
  /** 用户同意放弃（或正在问要不要放弃）的那一份编辑：不能再自动写下去；之后又改过就要重新问。 */
  abandoned: string | null = null;
  private closed = false;
  private loading = 0;
  private off: (() => void)[];

  constructor(readonly file: FileId) {
    void this.load();
    const later = () => {
      clearTimeout(this.refresh);
      this.refresh = setTimeout(() => void this.load(), 100);
    };
    this.off = [
      on('repo.changed', (e) => {
        if (e.root !== file.root) return;
        // 换分支等操作改了哪些文件不一定说得全，那时都重读。
        if (e.kinds.some((k) => k === 'head' || k === 'state') || (e.kinds.includes('worktree') && touches(e.paths, file.path))) later();
      }),
      on('files.changed', (e) => {
        if (e.root === file.root && touches(e.paths, file.path)) later();
      }),
    ];
    // 被忽略的文件（.env、日志）改了不会有通知，回到窗口时重新读一次。
    window.addEventListener('focus', later);
    this.off.push(() => window.removeEventListener('focus', later));
  }

  get state() {
    return this.use.getState();
  }

  /** 读取磁盘；没有未保存的编辑时直接替换，否则交给用户决定。 */
  load = async () => {
    const id = ++this.loading;
    await this.saving;
    try {
      const next = await rpc('content.load', { ref: { kind: 'worktree', ...this.file } });
      if (id !== this.loading) return;
      const s = this.state;
      if (s.disk && next.hash === s.disk.hash && next.exists === s.disk.exists) {
        // 之前读取失败过也一样：磁盘没变就不是冲突，恢复正常即可。
        if (s.conflict || s.error) this.use.setState({ conflict: null, error: null });
        return;
      }
      if (isDirty(s) && next.text !== s.text) this.use.setState({ conflict: next });
      else this.accept(next);
    } catch (e) {
      const err = toRpcError(e);
      if (id === this.loading && !isDirty(this.state)) this.use.setState({ error: { code: err.code, message: err.message } });
    }
  };

  private accept(p: ContentPayload) {
    this.failed = null;
    this.use.setState((s) => ({ disk: p, text: p.text, error: null, conflict: null, loads: s.loads + 1 }));
  }

  edit = (text: string) => {
    this.use.setState({ text });
    this.saveLater();
  };

  /** 过一会儿自动保存。 */
  saveLater() {
    clearTimeout(this.idle);
    // 保存可能卡在半路，等它失败时标签已经关了。
    if (!this.closed) this.idle = setTimeout(() => void this.save(), IDLE_SAVE);
  }

  /** 采用磁盘内容，丢弃编辑。 */
  takeDisk = () => {
    const c = this.state.conflict;
    if (c) this.accept(c);
  };
  /** 保留编辑，覆盖磁盘内容。 */
  keepMemory = () => {
    const c = this.state.conflict;
    if (!c) return Promise.resolve(true);
    const old = this.state.disk;
    // 文件被删掉时读到的编码与换行是默认值，要沿用原来的。
    const disk = !c.exists && old ? { ...c, encoding: old.encoding, bom: old.bom, eol: old.eol } : c;
    this.use.setState((s) => ({ disk, conflict: null, loads: s.loads + 1 }));
    return this.save(true);
  };

  /** 保存；没有改动时返回 true。manual 为用户主动保存，失败总会提示。 */
  save = async (manual = false): Promise<boolean> => {
    clearTimeout(this.idle);
    while (this.saving) await this.saving;
    const s = this.state;
    if (!isDirty(s)) return true;
    if (s.conflict || (!manual && (this.failed === s.text || this.abandoned === s.text))) return false;
    this.saving = this.write(s.text, s.disk!, manual).finally(() => (this.saving = null));
    return this.saving;
  };

  /** 页面正在消失：不等正在进行的那次保存，它的请求会一起取消。那次若已经写成，这一次会因为内容对不上而不生效。 */
  leave() {
    const s = this.state;
    if (isDirty(s) && !s.conflict && this.failed !== s.text && this.abandoned !== s.text) void this.write(s.text, s.disk!, false);
  }

  private async write(text: string, disk: ContentPayload, manual: boolean, encoding = disk.encoding): Promise<boolean> {
    // 原文件没有换行时统一用 LF。
    const eol = disk.eol === 'none' ? 'lf' : disk.eol;
    try {
      const { hash } = await rpc('content.save', { file: this.file, text, encoding, bom: disk.bom, eol, expectedHash: disk.exists ? disk.hash : null });
      this.failed = null;
      if (this.told) removeNotification(unsaved(this.file));
      this.told = false;
      // 保存前发起的读取已经过期。
      this.loading++;
      this.use.setState((s) => ({ disk: { ...disk, exists: true, text, hash, encoding, eol }, loads: s.loads + 1 }));
      return true;
    } catch (e) {
      const err = toRpcError(e);
      // 连不上服务器不是这段文字的问题，过一会儿再存，直到存成；只在第一次提示。
      if (err.code === 'transport') {
        this.saveLater();
        if (manual || !this.told) notify({ type: 'error', key: unsaved(this.file), title: tr('Cannot Save File', '无法保存文件'), content: err.message });
        this.told = true;
        return false;
      }
      this.failed = text;
      if (err.code === 'fileChanged') {
        setTimeout(() => void this.load());
        return false;
      }
      if (err.code === 'unencodable' && encoding.toLowerCase() !== 'utf-8') {
        if (!manual) {
          notify({
            type: 'warning',
            key: `save:${fileKey(this.file)}`,
            title: tr('Cannot Save File', '无法保存文件'),
            content: tr(`“${fileName(this.file.path)}” contains characters that cannot be encoded in ${encoding}`, `“${fileName(this.file.path)}” 含有无法用 ${encoding} 表示的字符`),
            actions: [{ text: tr('Convert to UTF-8', '转换为 UTF-8'), run: async () => void ((await this.saving), await this.write(this.state.text, this.state.disk!, true, 'UTF-8')) }],
          });
          return false;
        }
        const ok = await confirm({
          title: tr('Cannot Save File', '无法保存文件'),
          message: tr(`The text contains characters that cannot be encoded in ${encoding}. Save the file in UTF-8 instead?`, `文本含有无法用 ${encoding} 表示的字符。改用 UTF-8 保存？`),
          okText: tr('Convert to UTF-8', '转换为 UTF-8'),
          type: 'warning',
        });
        return !!ok && this.write(text, disk, manual, 'UTF-8');
      }
      notifyError(tr('Cannot Save File', '无法保存文件'), err);
      return false;
    }
  }

  dispose() {
    this.closed = true;
    if (this.told) removeNotification(unsaved(this.file));
    clearTimeout(this.idle);
    clearTimeout(this.refresh);
    this.off.forEach((f) => f());
  }
}

const docs = new Map<string, FileDocument>();
/** 哪些项目的标签开着这个文件。两个项目标签可以开着同一个仓库，关掉一个，另一个里的还要接着存。 */
const owners = new Map<string, Set<string>>();

/** 项目 `owner` 里开了这个文件的标签；`closeDocument` 对应释放。 */
export function ownDocument(file: FileId, owner: string) {
  const key = fileKey(file);
  owners.set(key, (owners.get(key) ?? new Set()).add(owner));
}

/** 取得文档，没有就新建。 */
export function openDocument(file: FileId): FileDocument {
  const key = fileKey(file);
  let d = docs.get(key);
  if (!d) docs.set(key, (d = new FileDocument(file)));
  return d;
}

/** 保存；保存失败时询问是否放弃。返回 false 表示用户要留下。文档仍然打开着。 */
export async function settleDocument(file: FileId): Promise<boolean> {
  const d = docs.get(fileKey(file));
  if (!d) return true;
  // 保存期间标签仍可输入，直到没有未保存的内容才算完。
  while (isDirty(d.state) && d.abandoned !== d.state.text) {
    if (await d.save(true)) continue;
    // 问的这段时间里连接可能恢复，不能抢在用户回答之前存下去。
    d.abandoned = d.state.text;
    const drop = await confirm({
      title: tr('Unsaved Changes', '未保存的更改'),
      message: tr(`“${fileName(file.path)}” could not be saved. Close it and discard your edits?`, `“${fileName(file.path)}” 未能保存。关闭并放弃你的编辑？`),
      okText: tr('Discard Changes', '放弃更改'),
      type: 'warning',
      danger: true,
    });
    if (!drop) {
      keepDocument(file);
      return false;
    }
    d.abandoned = d.state.text;
  }
  return true;
}

/** 用户最终留下了：之前同意放弃的编辑，下次关闭时要重新问。 */
export const keepDocument = (file: FileId) => {
  const d = docs.get(fileKey(file));
  if (!d || d.abandoned === null) return;
  d.abandoned = null;
  if (isDirty(d.state)) d.saveLater();
};

/** 标签关闭前调用。返回 false 阻止关闭。 */
export async function closeDocument(file: FileId, owner = ''): Promise<boolean> {
  if (!(await settleDocument(file))) return false;
  const key = fileKey(file);
  const left = owners.get(key);
  left?.delete(owner);
  if (left?.size) return true;
  owners.delete(key);
  docs.get(key)?.dispose();
  docs.delete(key);
  return true;
}

/** 写不下去的留给各自的提示，不影响其余文件。 */
export async function saveAllDocuments(): Promise<void> {
  await Promise.all([...docs.values()].map((d) => d.save()));
}

/** 页面正在消失时，把还没存的都交出去。 */
export const saveLeaving = () => docs.forEach((d) => d.leave());

/** 还没存的内容一共多少字节。 */
export const unsavedBytes = () => new Blob([...docs.values()].filter((d) => isDirty(d.state)).map((d) => d.state.text)).size;

export const documentText = (file: FileId): string | null => {
  const s = docs.get(fileKey(file))?.state;
  return s?.disk && isDirty(s) ? s.text : null;
};
