/** 说明文字：服务器给的是 Markdown，渲染成元素放进编辑器的浮层。 */
import { createRoot } from 'react-dom/client';
import { flushSync } from 'react-dom';
import { Code } from '@/features/markdown/Preview';
import { renderMarkdown } from '@/features/markdown/render';
import { openExternal } from '@/ui';
import './lang.css';

export function markupDom(markdown: string): { dom: HTMLElement; destroy: () => void } {
  const dom = document.createElement('div');
  dom.className = 'lang-doc';
  const root = createRoot(dom);
  const { body } = renderMarkdown(markdown, {
    image: () => null,
    code: (text, language) => <Code text={text} language={language} plain />,
    link: (href, children) =>
      /^https?:/i.test(href) ? (
        <a
          href={href}
          onClick={(e) => {
            e.preventDefault();
            void openExternal(href);
          }}
        >
          {children}
        </a>
      ) : (
        <>{children}</>
      ),
  });
  // 浮层按内容定位，要立刻有内容。
  flushSync(() => root.render(<>{body}</>));
  return { dom, destroy: () => setTimeout(() => root.unmount()) };
}
