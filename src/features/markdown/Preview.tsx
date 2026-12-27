/** Markdown 预览：随输入更新，与编辑器双向跟随滚动。 */
import { EditorView } from '@codemirror/view';
import type { LanguageSupport } from '@codemirror/language';
import { LanguageDescription } from '@codemirror/language';
import { languages } from '@codemirror/language-data';
import { classHighlighter, highlightTree } from '@lezer/highlight';
import { useDeferredValue, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { rpc } from '@/api/client';
import type { FileContext } from '@/app/fileHooks';
import { tr } from '@/i18n';
import { services } from '@/services';
import { IconButton, openExternal, tip } from '@/ui';
import { renderMarkdown } from './render';
import './markdown.css';

/** 项目内的相对地址 → 相对仓库根的路径；网址与绝对路径为 null。 */
export function resolve(file: string, href: string): string | null {
  const path = decode(href.split(/[?#]/)[0]);
  if (!path || /^[\w+.-]+:|^\/\//.test(href)) return null;
  const out = path.startsWith('/') ? [] : file.split('/').slice(0, -1);
  for (const p of path.split('/')) {
    if (p === '..') {
      if (!out.length) return null;
      out.pop();
    } else if (p && p !== '.') out.push(p);
  }
  return out.join('/');
}
const decode = (s: string) => {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
};

function Picture({ ctx, src, alt, style }: { ctx: FileContext; src: string; alt: string; style: Record<string, any> }) {
  const path = resolve(ctx.file.path, src);
  const [url, setUrl] = useState<string | null>(/^data:image\//i.test(src) ? src : null);
  useEffect(() => {
    if (path === null) return;
    let live = true;
    const root = ctx.file.root;
    rpc('content.load', { ref: ctx.rev ? { kind: 'revision', root, path, rev: ctx.rev } : { kind: 'worktree', root, path } }).then((c) => live && setUrl(c.imageDataUrl ?? (/\.svg$/i.test(path) && c.exists ? `data:image/svg+xml,${encodeURIComponent(c.text)}` : null)), () => {});
    return () => {
      live = false;
    };
  }, [path, ctx.file.root, ctx.rev]);
  if (url) return <img src={url} alt={alt} title={style.title} width={style.width} height={style.height} />;
  // 不自动访问网络：打开一份文档不应该让别人知道。
  if (/^https?:/i.test(src)) return <a className="md-remote" href={src} {...tip(src)} onClick={(e) => (e.preventDefault(), void openExternal(src))}>{alt || tr('Image', '图片')}</a>;
  return <span className="md-remote">{alt || src}</span>;
}

/** 带语法高亮的代码块。语言包按需加载，加载完之前先显示纯文字。 */
/** 代码块。plain：不带复制按钮，供说明浮层使用。 */
export function Code({ text, language, plain }: { text: string; language: string; plain?: boolean }) {
  const [lang, setLang] = useState<LanguageSupport | null>(null);
  useEffect(() => {
    let live = true;
    const d = language ? LanguageDescription.matchLanguageName(languages, language, true) : null;
    void d?.load().then((l) => live && setLang(l), () => {});
    return () => {
      live = false;
    };
  }, [language]);
  const parts = useMemo((): ReactNode[] => {
    if (!lang || text.length > 100_000) return [text];
    const out: ReactNode[] = [];
    let at = 0;
    highlightTree(lang.language.parser.parse(text), classHighlighter, (from, to, cls) => {
      if (from > at) out.push(text.slice(at, from));
      out.push(<span key={from} className={cls}>{text.slice(from, to)}</span>);
      at = to;
    });
    out.push(text.slice(at));
    return out;
  }, [lang, text]);
  return (
    <>
      {!plain && <IconButton className="md-copy" icon="copy" text={tr('Copy', '复制')} onClick={() => void services.copyToClipboard(text)} />}
      <pre><code>{parts}</code></pre>
    </>
  );
}

export function MarkdownPreview(ctx: FileContext) {
  const { file, text, handle, rev } = ctx;
  const box = useRef<HTMLDivElement>(null);
  const late = useDeferredValue(text);
  const goTo = (id: string) => [...box.current!.querySelectorAll<HTMLElement>('[data-id]')].find((e) => e.dataset.id === id)?.scrollIntoView({ block: 'start' });
  const { body, meta } = useMemo(
    () =>
      renderMarkdown(late, {
        image: (src, alt, style) => <Picture ctx={{ file, rev, text: '', handle: null }} src={src} alt={alt} style={style} />,
        code: (t, l) => <Code text={t} language={l} />,
        link: (href, children, title) => (
          <a
            href={href}
            {...tip(title ?? href)}
            onClick={(e) => {
              e.preventDefault();
              if (href.startsWith('#')) return goTo(decode(href.slice(1)).toLowerCase());
              if (/^(https?|mailto):/i.test(href)) return void openExternal(href);
              const path = resolve(file.path, href);
              if (path) services.openFile({ ref: rev ? { kind: 'revision', root: file.root, path, rev } : { kind: 'worktree', root: file.root, path }, line: /#L(\d+)/.exec(href) ? Number(/#L(\d+)/.exec(href)![1]) - 1 : undefined });
            }}
          >
            {children}
          </a>
        ),
      }),
    [late, file.root, file.path, rev],
  );

  // ── 跟随滚动 ──
  // 谁最后被操作谁带动另一边，否则两边会来回推。
  const leader = useRef<'editor' | 'preview'>('editor');
  useEffect(() => {
    const el = box.current;
    if (!handle || !el) return;
    const { view } = handle;
    const anchors = () => [...el.querySelectorAll<HTMLElement>('[data-line]')].map((e) => ({ line: Number(e.dataset.line), top: e.getBoundingClientRect().top - el.getBoundingClientRect().top + el.scrollTop }));
    const fromEditor = () => {
      if (leader.current !== 'editor') return;
      const top = view.scrollDOM.scrollTop;
      const block = view.lineBlockAtHeight(top);
      const line = view.state.doc.lineAt(block.from).number - 1 + (block.height ? Math.min(1, Math.max(0, (top - block.top) / block.height)) : 0);
      if (top <= 0) return void (el.scrollTop = 0);
      const list = anchors();
      const i = list.reduce((a, x, k) => (x.line <= line ? k : a), 0);
      const a = list[i];
      const b = list.slice(i + 1).find((x) => x.line > a.line);
      if (a) el.scrollTop = a.top + (b ? ((line - a.line) / (b.line - a.line)) * (b.top - a.top) : 0) - 12;
    };
    const fromPreview = () => {
      if (leader.current !== 'preview') return;
      const list = anchors();
      const y = el.scrollTop + 12;
      const i = list.reduce((a, x, k) => (x.top <= y ? k : a), 0);
      const a = list[i];
      const b = list.slice(i + 1).find((x) => x.line > a.line);
      if (!a) return;
      const line = a.line + (b && b.top > a.top ? ((y - a.top) / (b.top - a.top)) * (b.line - a.line) : 0);
      const l = view.state.doc.line(Math.min(view.state.doc.lines, Math.floor(line) + 1));
      view.scrollDOM.scrollTop = view.lineBlockAt(l.from).top + (line % 1) * view.defaultLineHeight;
    };
    const lead = (who: 'editor' | 'preview') => () => (leader.current = who);
    const [e, p] = [lead('editor'), lead('preview')];
    const events = ['wheel', 'pointerdown', 'keydown'] as const;
    events.forEach((n) => (view.dom.addEventListener(n, e, { passive: true }), el.addEventListener(n, p, { passive: true })));
    view.scrollDOM.addEventListener('scroll', fromEditor, { passive: true });
    el.addEventListener('scroll', fromPreview, { passive: true });
    return () => {
      events.forEach((n) => (view.dom.removeEventListener(n, e), el.removeEventListener(n, p)));
      view.scrollDOM.removeEventListener('scroll', fromEditor);
      el.removeEventListener('scroll', fromPreview);
    };
  }, [handle]);

  return (
    <div
      ref={box}
      className="md selectable"
      tabIndex={0}
      role="document"
      aria-label={tr('Preview', '预览')}
      // 双击某一段回到它在源码里的位置。
      onDoubleClick={(e) => {
        const line = (e.target as Element).closest<HTMLElement>('[data-line]')?.dataset.line;
        if (!handle || line === undefined || (e.target as Element).closest('a, button')) return;
        const pos = handle.view.state.doc.line(Math.min(handle.view.state.doc.lines, Number(line) + 1)).from;
        handle.view.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: 'center' }) });
        handle.focus();
      }}
    >
      <article>
        {meta && <pre className="md-meta">{meta}</pre>}
        {body}
      </article>
    </div>
  );
}
