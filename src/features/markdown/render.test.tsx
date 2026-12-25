// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { entity, renderMarkdown, slug } from './render';

const html = (s: string) =>
  renderToStaticMarkup(
    <>{renderMarkdown(s, {
      image: (src, alt) => <img src={src} alt={alt} />,
      link: (href, c) => <a href={href}>{c}</a>,
      code: (t, l) => <pre data-lang={l}>{t}</pre>,
    }).body}</>,
  ).replace(/<link rel="preload"[^>]*>/g, '').replace(/ data-(line|id)="[^"]*"/g, '').replace(/<span>(<(?:a|img)[^>]*\/?>(?:[^<]*<\/a>)?)<\/span>/g, '$1');

it('行内语法', () => {
  expect(html('a *b* **c** ~~d~~ `e<f` \\* &amp; <https://x.y>')).toBe('<p>a <em>b</em> <strong>c</strong> <del>d</del> <code>e&lt;f</code> * &amp; <a href="https://x.y">https://x.y</a></p>');
  expect(html('[t](u "T") [r][k] [k] [no] ![i](a.png)\n\n[k]: http://k')).toBe('<p><a href="u">t</a> <a href="http://k">r</a> <a href="http://k">k</a> [no] <img src="a.png" alt="i"/></p>');
  expect(html('a  \nb\nc')).toBe('<p>a<br/>b\nc</p>');
});

it('标题、列表、任务、引用', () => {
  expect(html('# 一 *二* #\n\nx\n===')).toBe('<h1>一 <em>二</em> </h1><h1>x\n</h1>');
  expect(html('- a\n- b\n  1. c\n')).toBe('<ul><li><span>a</span></li><li><span>b</span><ol><li><span>c</span></li></ol></li></ul>');
  expect(html('- [x] ok\n- [ ] no')).toBe('<ul><li class="md-task"><span><input type="checkbox" disabled="" readOnly="" checked=""/>  ok</span></li><li class="md-task"><span><input type="checkbox" disabled="" readOnly=""/>  no</span></li></ul>');
  expect(html('3. a\n\n4. b')).toBe('<ol start="3"><li><p>a</p></li><li><p>b</p></li></ol>');
  expect(html('> a\n> b')).toBe('<blockquote><p>a\n b</p></blockquote>');
  expect(html('> [!NOTE]\n> hi\n')).toBe('<div class="md-callout md-note"><div class="md-callout-title">Note</div><p> hi</p></div>');
});

it('代码与表格', () => {
  expect(html('```ts\na < b\n\nc\n```')).toBe('<div class="md-code"><pre data-lang="ts">a &lt; b\n\nc</pre></div>');
  expect(html('| a | b |\n|---|:-:|\n| 1 | |\n| `x` | 2 |')).toBe('<table><thead><tr><th>a</th><th style="text-align:center">b</th></tr></thead><tbody><tr><td>1</td><td style="text-align:center"></td></tr><tr><td><code>x</code></td><td style="text-align:center">2</td></tr></tbody></table>');
});

it('内嵌 HTML 只认安全的标签', () => {
  expect(html('<p align="center"><img src="a.png" width="3" onerror="x()"><script>alert(1)</script></p>')).toBe('<div><p style="text-align:center"><img src="a.png" alt=""/></p></div>');
  expect(html('a <kbd>Ctrl</kbd> <b onclick="x">b</b> <foo>c</foo><br>d')).toBe('<p>a <kbd>Ctrl</kbd> <b>b</b> c<br/>d</p>');
  expect(html('<details>\n<summary>S</summary>\n\n**x**\n\n</details>\n\nend')).toBe('<div><details>\n<summary>S</summary><p><strong>x</strong></p></details></div><p>end</p>');
  expect(html('<iframe src="x"></iframe>')).not.toContain('iframe');
});

it('开头的元信息不当正文，行号不变', () => {
  const r = renderMarkdown('---\ntitle: x\n---\n# h\n', { image: () => null, link: () => null, code: () => null });
  expect(r.meta).toBe('title: x');
  expect(renderToStaticMarkup(<>{r.body}</>)).toBe('<h1 data-line="3" data-id="h">h</h1>');
});

it('锚点与实体', () => {
  expect([slug('A b_c. 中文！'), entity('&#x41;'), entity('&zzz;'), entity('&#99999999;')]).toEqual(['a-b_c-中文', 'A', '&zzz;', '&#99999999;']);
});
