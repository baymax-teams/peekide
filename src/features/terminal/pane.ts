/** 一个 xterm 终端。实例不随 React 组件卸载，切换标签、收起窗口后内容都还在。 */
import { FitAddon } from '@xterm/addon-fit';
import { Terminal } from '@xterm/xterm';
import type { ILink, ITheme } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { actionsFor } from '@/actions/registry';
import { rpc } from '@/api/client';
import type { FileId } from '@/api/contract';
import { findLinks } from '@/features/run/links';
import { tr } from '@/i18n';
import { isMac } from '@/platform';
import { services } from '@/services';
import { notifyError } from '@/state/notifications';
import { useProject } from '@/state/project';
import { getSettings } from '@/state/settings';
import { openExternal } from '@/ui';
import { blinker } from '@/ui/blink';
import '../run/run.css';
import './terminal.css';

export interface TerminalPage {
  chunks: { text: string }[];
  next: number;
  /** 目前的末尾；比 next 大说明还有积压。 */
  end: number;
  ended: boolean;
  exit: number | null;
}
/** 终端的另一头：内置终端的 shell，或“运行”里选了在终端中运行的程序。 */
export interface TerminalSource {
  open(cols: number, rows: number): Promise<void>;
  read(from: number): Promise<TerminalPage>;
  write(data: string): Promise<unknown>;
  resize(cols: number, rows: number): Promise<unknown>;
}

const COLORS = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white', 'brightBlack', 'brightRed', 'brightGreen', 'brightYellow', 'brightBlue', 'brightMagenta', 'brightCyan', 'brightWhite'] as const;

function themeOf(el: HTMLElement): ITheme {
  const css = getComputedStyle(el);
  const v = (n: string) => css.getPropertyValue(n).trim();
  const t: ITheme = { background: v('--bg-editor'), foreground: v('--ed-fg'), cursor: v('--ed-fg'), cursorAccent: v('--bg-editor'), selectionBackground: v('--ed-selection') };
  COLORS.forEach((k, i) => (t[k] = v(`--an-${i}`)));
  return t;
}

/** 应用自己要用的键不交给终端里的程序：切换窗口、带修饰键的功能键、查找操作。 */
const forApp = (e: KeyboardEvent) => actionsFor(e).some((a) => a.id.startsWith('toolWindow.') || a.id.startsWith('terminal.') || a.id === 'app.findAction' || /^F\d+$/.test(e.key));

export class TerminalPane {
  readonly el = document.createElement('div');
  readonly term: Terminal;
  private fitter = new FitAddon();
  private opened = false;
  private disposed = false;
  private size = '';
  /** 还没发出去的输入。 */
  private pending = '';
  /** 程序还没启动，或有一份正在发。 */
  private busy = true;
  private cursor = blinker((on) => this.el.classList.toggle('term-cursor-off', !on));
  ended = false;
  /** 程序结束；code 为 null 表示被终止。 */
  onEnd: (code: number | null) => void = () => {};
  /** 结束后再按回车。 */
  onDismiss: () => void = () => {};

  constructor(private source: TerminalSource, private cwd: string) {
    this.el.className = 'term';
    const a = getSettings().appearance;
    this.term = new Terminal({ fontSize: a.editorFontSize, lineHeight: 1.2, scrollback: 10_000, cursorBlink: true, allowProposedApi: true, macOptionIsMeta: false });
    this.term.loadAddon(this.fitter);
    this.term.onData((d) => {
      if (this.ended) return void (d === '\r' && this.onDismiss());
      this.cursor.restart();
      void this.send(d);
    });
    this.term.onCursorMove(() => this.focused() && this.cursor.restart());
    this.term.attachCustomKeyEventHandler((e) => this.key(e));
    this.term.registerLinkProvider({ provideLinks: (y, done) => void this.links(y).then(done, () => done(undefined)) });
  }

  /** 一次只发一份，期间的输入攒到下一份：同时发出的几个请求先后不定，按键会错位。 */
  private async send(data: string) {
    this.pending += data;
    if (this.busy) return;
    this.busy = true;
    while (this.pending) {
      const d = this.pending;
      this.pending = '';
      await this.source.write(d).catch(() => {});
    }
    this.busy = false;
  }
  private focused() {
    return document.activeElement === this.term.textarea;
  }

  private key(e: KeyboardEvent): boolean {
    if (e.type !== 'keydown') return true;
    const mod = isMac ? e.metaKey : e.ctrlKey;
    const k = e.key.toLowerCase();
    if (mod && !e.altKey && k === 'c' && (this.term.hasSelection() || (e.shiftKey && !isMac))) {
      e.preventDefault();
      this.copy();
      return false;
    }
    // 交给浏览器产生 paste 事件，xterm 会处理多行与括号粘贴。
    if ((mod && !e.altKey && k === 'v') || (e.shiftKey && e.key === 'Insert')) return false;
    return !forApp(e);
  }
  copy() {
    const s = this.term.getSelection();
    if (s) void services.copyToClipboard(s);
    this.term.clearSelection();
  }

  attach(host: HTMLElement) {
    host.append(this.el);
    if (!this.opened) {
      this.opened = true;
      this.term.options.fontFamily = getComputedStyle(this.el).getPropertyValue('--font-mono').trim() || 'monospace';
      this.refreshTheme();
      this.term.open(this.el);
      this.term.textarea?.addEventListener('focus', () => !this.ended && this.cursor.restart());
      this.term.textarea?.addEventListener('blur', this.cursor.stop);
      this.fit();
      void this.run();
    } else this.fit();
  }
  detach() {
    this.cursor.stop();
    this.el.remove();
  }
  refreshTheme() {
    this.term.options.theme = themeOf(this.el);
  }
  focus() {
    this.term.focus();
  }
  fit() {
    if (!this.el.isConnected || !this.el.clientWidth || !this.el.clientHeight) return;
    this.fitter.fit();
    const size = `${this.term.cols}x${this.term.rows}`;
    if (size === this.size) return;
    const first = !this.size;
    this.size = size;
    if (!first && !this.ended) void this.source.resize(this.term.cols, this.term.rows).catch(() => {});
  }

  private async run() {
    try {
      await this.source.open(this.term.cols, this.term.rows);
    } catch (e) {
      notifyError(tr('Cannot Open the Terminal', '无法打开终端'), e);
      this.finish(null);
      return;
    }
    // 启动期间敲的键这时一并送出。
    this.busy = false;
    void this.send('');
    let from = 0;
    // 程序早就在跑、现在才来看（例如换回项目）：先把积压的写完再显示，不让人看着它从头滚一遍。
    let behind = true;
    const until = performance.now() + 3000;
    while (!this.disposed) {
      let page: TerminalPage;
      try {
        page = await this.source.read(from);
      } catch {
        // 已被关闭，或与后端断开。
        if (!this.disposed) this.finish(null);
        return;
      }
      from = page.next;
      // 等写进屏幕再取下一批：输出极快时不会越积越多。
      if (behind) this.el.classList.toggle('term-behind', page.next < page.end);
      if (page.chunks.length) await new Promise<void>((r) => this.term.write(page.chunks.map((c) => c.text).join(''), r));
      if (behind && (page.next >= page.end || performance.now() > until)) {
        behind = false;
        this.el.classList.remove('term-behind');
      }
      if (!page.chunks.length && page.ended) return this.finish(page.exit);
    }
  }
  private finish(code: number | null) {
    this.ended = true;
    // 积压的还没写完就断开了：有多少显示多少。
    this.el.classList.remove('term-behind');
    this.cursor.stop();
    this.term.options.cursorBlink = false;
    this.onEnd(code);
  }
  /** 灰色的一行说明。 */
  note(text: string) {
    this.term.write(`\r\n\x1b[90m${text}\x1b[0m\r\n`);
  }

  /** 一行里的网址与源码位置。中文占两格，字符位置要换算成格子。 */
  private async links(y: number): Promise<ILink[] | undefined> {
    const line = this.term.buffer.active.getLine(y - 1);
    if (!line) return;
    let text = '';
    const cells: number[] = [];
    for (let x = 0; x < line.length; x++) {
      const c = line.getCell(x);
      if (!c?.getWidth()) continue;
      const s = c.getChars() || ' ';
      for (let i = 0; i < s.length; i++) cells.push(x);
      text += s;
    }
    const found = findLinks(text.trimEnd());
    if (!found.length) return;
    const project = useProject.getState().project?.id;
    const names = found.flatMap((l) => (l.kind === 'file' ? [l.file] : []));
    const files: (FileId | null)[] = project && names.length ? await rpc('files.locate', { project, cwd: this.cwd, names }) : [];
    let k = 0;
    return found.flatMap((l): ILink[] => {
      const file = l.kind === 'file' ? files[k++] : null;
      if (l.kind === 'file' && !file) return [];
      return [
        {
          text: text.slice(l.from, l.to),
          range: { start: { x: cells[l.from] + 1, y }, end: { x: cells[l.to - 1] + 1, y } },
          activate: () => (l.kind === 'url' ? void openExternal(l.url) : services.openFile({ ref: { kind: 'worktree', ...file! }, line: l.line })),
        },
      ];
    });
  }

  dispose() {
    this.disposed = true;
    this.cursor.stop();
    this.el.remove();
    this.term.dispose();
  }
}
