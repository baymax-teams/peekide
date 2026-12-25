/**
 * 把 Markdown 语法树渲染成 React 元素。不经过 HTML 字符串，因此文档里的脚本、事件属性没有机会执行；
 * 内嵌的 HTML 只认一小部分标签，其余按文字显示。
 */
import { GFM, parser } from '@lezer/markdown';
import type { SyntaxNode } from '@lezer/common';
import { createElement } from 'react';
import type { ReactNode } from 'react';

export interface RenderOptions {
  /** 相对地址的图片；返回 null 时显示替代文字。 */
  image: (src: string, alt: string, props: Record<string, any>) => ReactNode;
  link: (href: string, children: ReactNode, title?: string) => ReactNode;
  code: (text: string, language: string) => ReactNode;
}

const md = parser.configure([GFM]);
const VOID = new Set(['br', 'hr', 'img']);
const TAGS = new Set(['br', 'hr', 'img', 'a', 'b', 'strong', 'i', 'em', 'u', 's', 'del', 'ins', 'kbd', 'sub', 'sup', 'code', 'pre', 'p', 'div', 'span', 'center', 'details', 'summary', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'ul', 'ol', 'li', 'table', 'thead', 'tbody', 'tr', 'td', 'th', 'blockquote', 'picture', 'small', 'mark']);

export const slug = (text: string) => text.trim().toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, '').replace(/\s/g, '-');

const ENTITY: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: '\u00a0', copy: '©', reg: '®', trade: '™', hellip: '…', mdash: '—', ndash: '–', middot: '·', rarr: '→', larr: '←', times: '×' };
export function entity(s: string): string {
  const m = /^&(?:#x([\da-f]+)|#(\d+)|(\w+));$/i.exec(s);
  if (!m) return s;
  const n = m[1] ? parseInt(m[1], 16) : m[2] ? Number(m[2]) : 0;
  if (n) return n > 0 && n < 0x110000 ? String.fromCodePoint(n) : s;
  return ENTITY[m[3]] ?? s;
}

export interface Rendered {
  body: ReactNode[];
  /** `---` 包起来的开头部分。 */
  meta: string | null;
}

export function renderMarkdown(source: string, o: RenderOptions): Rendered {
  const front = /^---\n([\s\S]*?)\n---(?:\n|$)/.exec(source);
  // 前置信息换成同样行数的空行，后面的行号才对得上。
  const text = front ? front[0].replace(/[^\n]/g, ' ') + source.slice(front[0].length) : source;
  const tree = md.parse(text);
  const lines: number[] = [0];
  for (let i = text.indexOf('\n'); i >= 0; i = text.indexOf('\n', i + 1)) lines.push(i + 1);
  const lineOf = (pos: number) => {
    let a = 0;
    let b = lines.length;
    while (b - a > 1) {
      const m = (a + b) >> 1;
      if (lines[m] <= pos) a = m;
      else b = m;
    }
    return a;
  };
  const slice = (n: { from: number; to: number }) => text.slice(n.from, n.to);
  const kids = (n: SyntaxNode) => {
    const out: SyntaxNode[] = [];
    for (let c = n.firstChild; c; c = c.nextSibling) out.push(c);
    return out;
  };

  const refs = new Map<string, { href: string; title?: string }>();
  const key = (label: string) => label.replace(/^\[|\]$/g, '').trim().toLowerCase().replace(/\s+/g, ' ');
  tree.iterate({
    enter(n) {
      if (n.name !== 'LinkReference') return;
      const c = kids(n.node);
      const label = c.find((x) => x.name === 'LinkLabel');
      const url = c.find((x) => x.name === 'URL');
      const title = c.find((x) => x.name === 'LinkTitle');
      if (label && url) refs.set(key(slice(label)), { href: slice(url).replace(/^<|>$/g, ''), title: title && slice(title).slice(1, -1) });
    },
  });

  let k = 0;
  const el = (tag: string, props: Record<string, any> | null, ...children: ReactNode[]) => createElement(tag, { key: k++, ...props }, ...children);
  const ids = new Map<string, number>();
  const plain = (n: SyntaxNode): string => {
    const c = kids(n).filter((x) => !/Mark$|^URL$|^LinkTitle$|^LinkLabel$/.test(x.name));
    let out = '';
    let at = n.from;
    const skip = kids(n).filter((x) => /Mark$|^URL$|^LinkTitle$|^LinkLabel$/.test(x.name));
    for (const x of [...c, ...skip].sort((a, b) => a.from - b.from)) {
      out += text.slice(at, x.from);
      if (c.includes(x)) out += plain(x);
      at = x.to;
    }
    return out + text.slice(at, n.to);
  };

  // ── 行内 ──
  type Html = { tag: string; props: Record<string, any>; out: ReactNode[] };
  const inline = (n: SyntaxNode, from = n.from, to = n.to): ReactNode[] => {
    const stack: Html[] = [{ tag: '', props: {}, out: [] }];
    const push = (...x: ReactNode[]) => stack[stack.length - 1].out.push(...x);
    const raw = (a: number, b: number) => {
      // 段落里的换行等同空格。
      if (b > a) push(text.slice(a, b).replace(/\n[ \t>]*/g, '\n'));
    };
    const close = (tag: string) => {
      const i = stack.map((h) => h.tag).lastIndexOf(tag);
      if (i <= 0) return;
      while (stack.length > i) {
        const h = stack.pop()!;
        push(htmlElement(h.tag, h.props, h.out));
      }
    };
    let at = from;
    for (const c of kids(n)) {
      if (c.to <= from || c.from >= to) continue;
      raw(at, Math.max(at, c.from));
      at = c.to;
      switch (c.name) {
        case 'EmphasisMark': case 'StrikethroughMark': case 'CodeMark': case 'HeaderMark': case 'QuoteMark': case 'LinkMark': break;
        case 'Emphasis': push(el('em', null, ...inline(c))); break;
        case 'StrongEmphasis': push(el('strong', null, ...inline(c))); break;
        case 'Strikethrough': push(el('del', null, ...inline(c))); break;
        case 'InlineCode': {
          const marks = kids(c);
          push(el('code', null, text.slice(marks[0].to, marks[marks.length - 1].from).replace(/\n/g, ' ').replace(/^ (.*[^ ].*) $/, '$1')));
          break;
        }
        case 'HardBreak': push(el('br', null)); break;
        case 'Escape': push(slice(c).slice(1)); break;
        case 'Entity': push(entity(slice(c))); break;
        case 'Autolink': case 'URL': {
          const url = slice(c).replace(/^<|>$/g, '');
          push(o.link(/^[\w+.-]+:/.test(url) ? url : url.includes('@') ? `mailto:${url}` : `https://${url}`, url));
          break;
        }
        case 'Link': case 'Image': push(link(c)); break;
        case 'HTMLTag': {
          const t = parseTag(slice(c));
          if (!t || !TAGS.has(t.tag)) push(t ? '' : slice(c));
          else if (t.close) close(t.tag);
          else if (VOID.has(t.tag) || t.self) push(htmlElement(t.tag, t.props, []));
          else stack.push({ tag: t.tag, props: t.props, out: [] });
          break;
        }
        case 'Comment': case 'ProcessingInstruction': break;
        case 'TaskMarker': push(el('input', { type: 'checkbox', disabled: true, checked: /x/i.test(slice(c)), readOnly: true }), ' '); break;
        default: push(...inline(c));
      }
    }
    raw(at, to);
    while (stack.length > 1) {
      const h = stack.pop()!;
      push(htmlElement(h.tag, h.props, h.out));
    }
    return stack[0].out;
  };
  const link = (n: SyntaxNode): ReactNode => {
    const c = kids(n);
    const url = c.find((x) => x.name === 'URL');
    const label = c.find((x) => x.name === 'LinkLabel');
    const marks = c.filter((x) => x.name === 'LinkMark');
    const inner: [number, number] = [marks[0].to, (marks[1] ?? marks[0]).from];
    const words = text.slice(...inner);
    const title = c.find((x) => x.name === 'LinkTitle');
    const ref = url ? { href: slice(url).replace(/^<|>$/g, ''), title: title && slice(title).slice(1, -1) } : refs.get(key(label && slice(label) !== '[]' ? slice(label) : words));
    // 没有对应定义的 [文字] 原样显示。
    if (!ref) return url === undefined && marks.length > 2 ? '' : slice(n);
    if (n.name === 'Image') return <span key={k++}>{o.image(ref.href, words, { title: ref.title })}</span>;
    return <span key={k++}>{o.link(ref.href, inline(n, ...inner), ref.title)}</span>;
  };

  // ── 内嵌 HTML ──
  const htmlElement = (tag: string, props: Record<string, any>, children: ReactNode[]): ReactNode => {
    if (tag === 'img') return <span key={k++}>{o.image(props.src ?? '', props.alt ?? '', { width: props.width, height: props.height, title: props.title })}</span>;
    if (tag === 'a') return <span key={k++}>{props.href ? o.link(props.href, children, props.title) : children}</span>;
    if (tag === 'center') return el('div', { style: { textAlign: 'center' } }, ...children);
    if (tag === 'picture') return el('span', null, ...children);
    const p: Record<string, any> = {};
    if (/^(left|center|right)$/.test(props.align ?? '')) p.style = { textAlign: props.align };
    if (tag === 'details' && 'open' in props) p.open = true;
    if ((tag === 'td' || tag === 'th') && /^\d+$/.test(props.colspan ?? '')) p.colSpan = Number(props.colspan);
    if ((tag === 'td' || tag === 'th') && /^\d+$/.test(props.rowspan ?? '')) p.rowSpan = Number(props.rowspan);
    if (VOID.has(tag)) return el(tag, p);
    // React 不允许表格各层之间有空白文字。
    const c = /^(table|thead|tbody|tr)$/.test(tag) ? children.filter((x) => typeof x !== 'string' || x.trim()) : children;
    return el(tag, p, ...c);
  };
  const fromDom = (node: Node): ReactNode => {
    if (node.nodeType === 3) return node.nodeValue;
    if (node.nodeType !== 1) return null;
    const e = node as Element;
    const tag = e.tagName.toLowerCase();
    if (/^(script|style|iframe|object|embed|template|noscript|svg|math)$/.test(tag)) return null;
    const children = [...e.childNodes].map(fromDom);
    if (!TAGS.has(tag)) return <span key={k++}>{children}</span>;
    return htmlElement(tag, Object.fromEntries([...e.attributes].map((a) => [a.name.toLowerCase(), a.value])), children);
  };

  // ── 块 ──
  const at = (n: { from: number }) => ({ 'data-line': lineOf(n.from) });
  const blocks = (n: SyntaxNode, tight = false): ReactNode[] => {
    const list = kids(n).filter((c) => !/Mark$/.test(c.name));
    const out: ReactNode[] = [];
    for (let i = 0; i < list.length; i++) {
      const c = list[i];
      // `<details>` 与 `</details>` 之间隔着 Markdown 内容，要合在一起。
      if (c.name === 'HTMLBlock') {
        const open = /^<(details|div|p|center|table)\b[^>]*>/i.exec(slice(c));
        const tag = open?.[1].toLowerCase();
        if (tag && !new RegExp(`</${tag}\\s*>`, 'i').test(slice(c))) {
          const end = list.findIndex((x, j) => j > i && x.name === 'HTMLBlock' && new RegExp(`^</${tag}\\s*>`, 'i').test(slice(x)));
          if (end > 0) {
            const inner: ReactNode[] = [];
            const head = fromDom(new DOMParser().parseFromString(slice(c), 'text/html').body.firstChild!);
            for (const x of list.slice(i + 1, end)) inner.push(block(x, false));
            out.push(el('div', at(c), wrap(head, inner)));
            i = end;
            continue;
          }
        }
      }
      out.push(block(c, tight));
    }
    return out;
  };
  /** 把后续内容放进已经生成的元素里。 */
  const wrap = (head: ReactNode, inner: ReactNode[]): ReactNode => {
    if (!head || typeof head !== 'object' || !('props' in head)) return inner;
    const h = head as { type: any; key: any; props: any };
    return createElement(h.type, { ...h.props, key: k++ }, h.props.children, ...inner);
  };
  const heading = (n: SyntaxNode, level: number) => {
    const marks = kids(n).filter((c) => c.name === 'HeaderMark');
    const setext = n.name.startsWith('Setext');
    const from = setext ? n.from : (marks[0]?.to ?? n.from);
    const to = setext ? marks[0].from : (marks[1]?.from ?? n.to);
    const base = slug(plain(n).replace(/^#+|#+$/g, '').replace(/\n[=-]+$/, ''));
    const seen = ids.get(base) ?? 0;
    ids.set(base, seen + 1);
    const body = inline(n, from, to);
    if (typeof body[0] === 'string') body[0] = body[0].trimStart();
    return el(`h${level}`, { ...at(n), 'data-id': seen ? `${base}-${seen}` : base }, ...body);
  };
  const block = (n: SyntaxNode, tight: boolean): ReactNode => {
    const h = /^(?:ATX|Setext)Heading(\d)$/.exec(n.name);
    if (h) return heading(n, Number(h[1]));
    switch (n.name) {
      case 'Paragraph': case 'Task': return tight ? <span key={k++} {...at(n)}>{inline(n)}</span> : el('p', at(n), ...inline(n));
      case 'Blockquote': return callout(n) ?? el('blockquote', at(n), ...blocks(n));
      case 'HorizontalRule': return el('hr', at(n));
      case 'BulletList': case 'OrderedList': {
        const items = kids(n).filter((c) => c.name === 'ListItem');
        // 各项之间有空行的是松散列表，段落保留间距。
        const loose = /\n[ \t]*\n/.test(items.map(slice).join('\u0000').trimEnd()) || items.some((x, i) => i > 0 && /\n[ \t]*\n/.test(text.slice(items[i - 1].from, x.from)));
        const first = Number(/\d+/.exec(slice(items[0]))?.[0] ?? 1);
        return el(n.name === 'BulletList' ? 'ul' : 'ol', { ...at(n), ...(n.name === 'OrderedList' && first !== 1 ? { start: first } : null) }, ...items.map((x) => el('li', { ...at(x), className: x.getChild('Task') ? 'md-task' : undefined }, ...blocks(x, !loose))));
      }
      case 'FencedCode': case 'CodeBlock': {
        const info = n.getChild('CodeInfo');
        const parts = n.getChildren('CodeText');
        const code = parts.map(slice).join('').replace(/\n[ ]{4}/g, n.name === 'CodeBlock' ? '\n' : '$&');
        return <div key={k++} className="md-code" {...at(n)}>{o.code(code, info ? slice(info).split(/[\s{,]/)[0].toLowerCase() : '')}</div>;
      }
      case 'Table': {
        const rows = kids(n);
        const align = (rows.find((r) => r.name === 'TableDelimiter') ? slice(rows.find((r) => r.name === 'TableDelimiter')!) : '').replace(/^\||\|$/g, '').split('|').map((c) => (/^\s*:-+:\s*$/.test(c) ? 'center' : /-:\s*$/.test(c) ? 'right' : undefined));
        const row = (r: SyntaxNode, tag: 'td' | 'th') => {
          // 空单元格在语法树里没有节点，按分隔符的位置补上。
          const cells: (SyntaxNode | null)[] = [];
          let open = !slice(r).startsWith('|');
          let cell: SyntaxNode | null = null;
          for (const c of kids(r)) {
            if (c.name === 'TableDelimiter') {
              if (open) cells.push(cell);
              open = true;
              cell = null;
            } else cell = c;
          }
          if (cell) cells.push(cell);
          return el('tr', at(r), ...cells.map((c, i) => el(tag, align[i] ? { style: { textAlign: align[i] } } : null, ...(c ? inline(c) : []))));
        };
        return el('table', at(n), el('thead', null, ...rows.filter((r) => r.name === 'TableHeader').map((r) => row(r, 'th'))), el('tbody', null, ...rows.filter((r) => r.name === 'TableRow').map((r) => row(r, 'td'))));
      }
      case 'HTMLBlock': return el('div', at(n), ...[...new DOMParser().parseFromString(slice(n), 'text/html').body.childNodes].map(fromDom));
      case 'LinkReference': case 'CommentBlock': case 'ProcessingInstructionBlock': return null;
      default: return el('div', at(n), ...inline(n));
    }
  };
  /** GitHub 的提示块：`> [!NOTE]`。 */
  const callout = (n: SyntaxNode): ReactNode | null => {
    const m = /^>\s*\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\][ \t]*\n/i.exec(slice(n));
    if (!m) return null;
    const kind = m[1].toLowerCase();
    const list = kids(n).filter((c) => !/Mark$/.test(c.name));
    const first = list[0];
    const skip = n.from + m[0].length;
    const rest = first && first.to > skip ? [el('p', at(first), ...inline(first, skip, first.to))] : [];
    return el('div', { ...at(n), className: `md-callout md-${kind}` }, el('div', { className: 'md-callout-title' }, m[1][0] + m[1].slice(1).toLowerCase()), ...rest, ...list.slice(1).map((c) => block(c, false)));
  };

  return { body: blocks(tree.topNode), meta: front ? front[1] : null };
}

/** 标签写法；不完整的返回 null。 */
function parseTag(s: string): { tag: string; close: boolean; self: boolean; props: Record<string, string> } | null {
  const m = /^<(\/?)([a-z][\w-]*)([\s\S]*?)(\/?)>$/i.exec(s);
  if (!m) return null;
  const props: Record<string, string> = {};
  for (const a of m[3].matchAll(/([\w-]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+)))?/g)) props[a[1].toLowerCase()] = a[2] ?? a[3] ?? a[4] ?? '';
  return { tag: m[2].toLowerCase(), close: !!m[1], self: !!m[4], props };
}
