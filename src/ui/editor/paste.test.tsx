/** Windows 剪贴板里的换行是 \r\n；留在文档里会让保存后的文件多出空行。 */
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import type { Root } from 'react-dom/client';
import { EditorView } from '@codemirror/view';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { edit } from '@/app/editing';
import { CodeEditor, CommitMessageEditor } from './index';

(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
const CRLF = 'a\r\nb\rc\r\n';
let root: Root;
let host: HTMLElement;

beforeEach(() => {
  host = document.body.appendChild(document.createElement('div'));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

const view = () => EditorView.findFromDOM(host.querySelector<HTMLElement>('.cm-editor')!)!;
function paste() {
  const e = new Event('paste', { bubbles: true, cancelable: true });
  Object.assign(e, { clipboardData: { types: ['text/plain'], getData: (t: string) => (t === 'text/plain' ? CRLF : '') } });
  act(() => void view().contentDOM.dispatchEvent(e));
}

it('粘贴进代码编辑器时统一换行', () => {
  const onChange = vi.fn();
  act(() => root.render(<CodeEditor value="" docKey="f" fileName="f.txt" onChange={onChange} />));
  paste();
  expect(view().state.doc.toString()).toBe('a\nb\nc\n');
  expect(onChange).toHaveBeenLastCalledWith('a\nb\nc\n');
});

it('粘贴进提交消息时统一换行', () => {
  act(() => root.render(<CommitMessageEditor value="" onChange={() => {}} />));
  paste();
  expect(view().state.doc.toString()).toBe('a\nb\nc\n');
});

it('从菜单粘贴时同样统一换行', async () => {
  vi.stubGlobal('navigator', Object.assign(Object.create(navigator), { clipboard: { readText: async () => CRLF } }));
  act(() => root.render(<CodeEditor value="" docKey="f" fileName="f.txt" onChange={() => {}} />));
  view().contentDOM.focus();
  await act(() => edit('paste'));
  expect(view().state.doc.toString()).toBe('a\nb\nc\n');
});
