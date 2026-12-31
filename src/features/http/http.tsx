/** `.http` 文件：行号旁发送请求，响应显示在旁边的标签里。 */
import { useEffect, useMemo, useState } from 'react';
import { create } from 'zustand';
import { rpc, toRpcError } from '@/api/client';
import type { FileId, HttpResponse } from '@/api/contract';
import type { FileContext } from '@/app/fileHooks';
import { without } from '@/host';
import { tr } from '@/i18n';
import { services } from '@/services';
import { openEditor } from '@/state/layout';
import { notify, notifyError } from '@/state/notifications';
import { currentProject, useProject } from '@/state/project';
import { getSettings, setUiState } from '@/state/settings';
import { runTask } from '@/state/tasks';
import { Banner, Button, Tabs, choose, confirm, openMenuAt } from '@/ui';
import type { MenuEntry } from '@/ui';
import { CodeEditor } from '@/ui/editor';
import type { GutterSlot } from '@/ui/editor';
import './http.css';

export const HTTP_FILE = /\.(http|rest)$/i;
const envKey = (path: string) => `http.env:${path}`;

interface Found {
  requests: { line: number; name: string; method: string }[];
  environments: string[];
}

export function useHttpGutter({ file, rev, text }: FileContext): GutterSlot | null {
  const on = !rev && HTTP_FILE.test(file.path);
  const project = useProject((s) => s.project?.id);
  const [found, setFound] = useState<Found | null>(null);
  useEffect(() => {
    if (!on || !project) return setFound(null);
    let live = true;
    const t = setTimeout(() => rpc('http.requests', { project, file: { root: file.root, path: file.path }, text }).then((r) => live && setFound((o) => (JSON.stringify(o) === JSON.stringify(r) ? o : r)), () => {}), 250);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [on, project, file.root, file.path, text]);
  return useMemo(() => {
    if (!found?.requests.length) return null;
    const at = new Map(found.requests.map((r) => [r.line, r]));
    return {
      id: 'http', width: 16,
      cell: (line) => {
        const r = at.get(line);
        return r ? { key: `http:${r.name}`, icon: 'runGutter', title: tr(`Send “${r.name}”`, `发送“${r.name}”`), role: 'button', className: 'run-gutter' } : null;
      },
      onClick: ({ line, view }) => {
        if (at.has(line)) void send(file, view.state.doc.toString(), line, found.environments);
      },
      onContextMenu: ({ line, event, view }) => {
        if (!at.has(line)) return;
        event.preventDefault();
        const now = view.state.doc.toString();
        openMenuAt({ left: event.clientX, right: event.clientX, top: event.clientY, bottom: event.clientY }, () => menu(file, now, line, found.environments));
      },
    } satisfies GutterSlot;
  }, [found, file.root, file.path]);
}

const environment = () => getSettings().ui[envKey(currentProject().path)] as string | undefined;
const pickEnv = (e: string | undefined) => setUiState(envKey(currentProject().path), e);

function menu(file: FileId, text: string, line: number, environments: string[]): MenuEntry[] {
  const now = environment();
  return [
    { text: tr('Send Request', '发送请求'), icon: 'run', run: () => send(file, text, line, environments) },
    environments.length > 0 && { text: tr('Environment', '环境'), submenu: [{ text: tr('None', '不使用'), checked: now === '', run: () => pickEnv('') }, ...environments.map((e) => ({ text: e, checked: e === now, run: () => pickEnv(e) }))] },
    '-',
    { text: tr('Copy as cURL', '复制为 cURL 命令'), icon: 'copy', run: async () => { try { await services.copyToClipboard(await rpc('http.curl', { project: currentProject().id, file: pick(file), text, line, env: now || undefined })); } catch (e) { explain(e); } } },
  ];
}
const pick = (f: FileId): FileId => ({ root: f.root, path: f.path });

function explain(e: unknown) {
  const x = toRpcError(e);
  if (x.code === 'canceled') return;
  const title = tr('Request Failed', '请求失败');
  if (x.code === 'undefinedVariable') return void notify({ type: 'error', title, content: tr(`These variables have no value: ${x.details?.names.join(', ')}. Define them in the file (@name = value) or in http-client.env.json and choose an environment.`, `这些变量没有值：${x.details?.names.join('、')}。可以在文件里写“@名字 = 值”，或写进 http-client.env.json 再选择环境。`) });
  if (x.code === 'noCurl') return void notify({ type: 'error', title, content: tr('curl was not found on this computer', '这台电脑上没有找到 curl') });
  notifyError(title, x);
}

const useResponse = create<{ response: HttpResponse | null; name: string }>(() => ({ response: null, name: '' }));

async function send(file: FileId, text: string, line: number, environments: string[], insecure = false): Promise<void> {
  let env = environment();
  // 定义了环境却从没选过：先问一次，之后记住。
  if (env === undefined && environments.length) {
    env = environments.length === 1 ? environments[0] : await choose<string>({ title: tr('Environment', '选择环境'), items: environments.map((e) => ({ value: e, text: e })) });
    if (env === undefined) return;
    pickEnv(env);
  }
  try {
    const response = await runTask(tr('Sending request…', '正在发送请求…'), (taskId) => rpc('http.send', { project: currentProject().id, file: pick(file), text, line, env: env || undefined, insecure, taskId }));
    const name = `${response.method} ${response.url.replace(/^https?:\/\/[^/]+/, '').split('?')[0] || '/'}`;
    useResponse.setState({ response, name });
    openEditor({ id: 'http-response', title: tr(`Response: ${name}`, `响应：${name}`), icon: 'download', component: ResponseTab, props: {} });
  } catch (e) {
    const x = toRpcError(e);
    // 60：证书没有通过验证。自签名的开发环境很常见。
    if (x.code === 'requestFailed' && x.details?.curl === 60 && !insecure) {
      if (await confirm({ title: tr('Certificate Problem', '证书有问题'), message: `${x.message}\n\n${tr('Send anyway without checking the certificate? The connection could be intercepted.', '不检查证书，仍然发送？连接有可能被别人截获。')}`, type: 'warning', okText: tr('Send Anyway', '仍然发送') })) return send(file, text, line, environments, true);
      return;
    }
    explain(e);
  }
}

/** JSON 排好缩进；不是 JSON 时原样。 */
export function pretty(text: string, type: string): string {
  if (!/json/i.test(type) && !/^\s*[[{]/.test(text)) return text;
  try {
    // 超过安全范围的整数经过解析会变，保持原样。
    if (/(?<![\w."])\d{16,}(?![\w."])/.test(text)) return text;
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}
const kind = (type: string) => (/json/i.test(type) ? 'a.json' : /html/i.test(type) ? 'a.html' : /xml/i.test(type) ? 'a.xml' : /javascript/i.test(type) ? 'a.js' : /css/i.test(type) ? 'a.css' : 'a.txt');
const size = (n: number) => (n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`);

function ResponseTab() {
  const { response: r } = useResponse();
  const [tab, setTab] = useState<'body' | 'headers'>('body');
  const type = r?.headers.find((h) => h[0].toLowerCase() === 'content-type')?.[1] ?? '';
  const body = useMemo(() => (r?.text === undefined ? null : pretty(r.text, type)), [r]);
  if (!r) return null;
  const ok = r.status < 300;
  return (
    <div className="httpr">
      <div className="httpr-bar">
        <b className={ok ? 'tests-ok' : r.status < 400 ? '' : 'dbg-bad'}>{r.status} {r.reason}</b>
        <span className="secondary">{r.time < 1000 ? tr(`${r.time} ms`, `${r.time} 毫秒`) : tr(`${(r.time / 1000).toFixed(2)} s`, `${(r.time / 1000).toFixed(2)} 秒`)}</span>
        <span className="secondary">{size(r.size)}</span>
        <span className="secondary ellipsis selectable" title={r.url}>{r.url}</span>
        <span className="tw-spacer" />
        <Tabs variant="tool" tabs={[{ id: 'body', title: tr('Body', '内容'), closable: false }, { id: 'headers', title: tr(`Headers (${r.headers.length})`, `响应头（${r.headers.length}）`), closable: false }]} active={tab} onSelect={(t) => setTab(t as typeof tab)} onClose={() => {}} label={tr('Response', '响应')} />
      </div>
      <div className="httpr-body">
        {tab === 'headers' ? (
          <CodeEditor value={r.headers.map(([k, v]) => `${k}: ${v}`).join('\n')} readOnly lineNumbers={false} ariaLabel={tr('Headers', '响应头')} />
        ) : body === null ? (
          <Banner type="info" actions={without('desktop') ? [] : [{ text: tr('Show File', '显示文件'), run: () => void rpc('app.revealInFileManager', { path: r.file }) }]}>{tr('The content is binary or too large to show. It was saved to a file.', '内容是二进制或过大，没有显示，已存成文件。')}</Banner>
        ) : body === '' ? (
          <div className="secondary httpr-empty">{tr('The response has no content', '响应没有内容')}</div>
        ) : (
          <CodeEditor value={body} docKey={r.file} fileName={kind(type)} readOnly ariaLabel={tr('Body', '内容')} />
        )}
      </div>
      {tab === 'body' && body && <div className="httpr-copy"><Button onClick={() => void services.copyToClipboard(body)}>{tr('Copy', '复制')}</Button></div>}
    </div>
  );
}
