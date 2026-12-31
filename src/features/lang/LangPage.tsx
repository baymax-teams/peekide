/** 设置页“代码理解”：按语言打开语言服务器，改动立即生效。 */
import { useEffect, useState } from 'react';
import { rpc } from '@/api/client';
import type { LangStatus } from '@/api/contract';
import { host } from '@/host';
import { tr } from '@/i18n';
import { declaredSdk, declaredServer, extText } from '@/state/extensions';
import { notifyError } from '@/state/notifications';
import { currentProject, useProject } from '@/state/project';
import { Button, Checkbox, EmptyState, Spinner, confirm, tip } from '@/ui';
import { allowServer, installServer, languageName, reloadLang, useLang, watchAll } from './store';
import './lang.css';

const LACKS = (): Record<string, string> => ({
  jdk21: tr('Needs JDK 21 or later to run. Your project can keep using its own JDK. Add one on the SDK page', '需要 JDK 21 以上才能运行，项目仍用自己的 JDK。可以在“SDK”页添加'),
  node: tr('Needs Node.js', '需要 Node.js'),
  python: tr('Needs Python', '需要 Python'),
  go: tr('Needs Go', '需要 Go'),
  rustup: tr('Needs rustup', '需要 rustup'),
});
const ABOUT = (): Record<string, string> => ({
  java: tr('About 1 GB of memory. Imports the whole Maven or Gradle project the first time', '约占 1 GB 内存，第一次要导入整个 Maven 或 Gradle 项目'),
  typescript: tr('Part of TypeScript 7. Uses the one in the project when there is one', '随 TypeScript 7 提供，项目里有就用项目的'),
  python: tr('By Astral. Finds packages in the environment chosen for the project', 'Astral 出品，能找到项目所选环境里的包'),
  go: tr('The official Go language server', 'Go 官方的语言服务器'),
  rust: tr('Added to your toolchain with rustup. 0.7 to 2 GB of memory, more with many dependencies', '通过 rustup 装进你的工具链。约占 0.7～2 GB 内存，依赖越多占得越多'),
});
const SOURCE = () => ({ project: tr('from the project', '项目自带'), system: host ? tr('installed on the server', '服务器上已安装') : tr('installed on this computer', '本机已安装'), app: tr('installed by PeekIDE', '由 PeekIDE 安装') });
const size = (n: number) => (n > 1 << 30 ? `${(n / (1 << 30)).toFixed(1)} GB` : `${Math.round(n / (1 << 20))} MB`);

function stateText(s: LangStatus): string {
  switch (s.state) {
    case 'starting': return tr('Starting…', '正在启动…');
    case 'busy': return s.progress ?? tr('Working…', '正在准备…');
    case 'ready': return tr('Running', '运行中');
    case 'idle': return tr('Starts when you open a file', '打开相应的文件时启动');
    case 'failed': return tr('Failed', '出错');
    case 'ask': return tr('Not allowed in this project yet', '还没有允许在此项目中使用');
    case 'denied': return tr('Not used in this project', '此项目不使用');
    case 'missing':
    case 'off': return '';
  }
}

export function LangPage() {
  const { servers, all } = useLang();
  const project = useProject((s) => s.project);
  useEffect(() => {
    watchAll(true);
    void reloadLang();
    // 内存占用会变。
    const t = setInterval(() => void reloadLang(), 5000);
    return () => {
      watchAll(false);
      clearInterval(t);
    };
  }, []);
  if (!project) return <EmptyState lines={[tr('Open a project first', '请先打开一个项目')]} />;
  if (!all) return <Spinner />;
  return (
    <div className="lang">
      <p className="set-comment">
        {tr(
          'Go to Definition and member completion already work from your source files. For exact results, including generics and libraries, turn on the language server of the languages you use. It runs as a separate program and stops after 15 minutes without use. It can also run programs and build scripts that come with a project, so other projects ask before using it.',
          '跳到定义和成员补全默认就能用，依据的是项目里的源码。想要完全准确，包括泛型和第三方库，可以为常用的语言打开语言服务器。它是单独的程序，15 分钟不用会自动停掉。它会运行项目自带的程序和构建脚本，所以在别的项目里第一次用到时会先问你。',
        )}
      </p>
      {servers.map((s) => <Row key={s.server} s={s} />)}
    </div>
  );
}

function Row({ s }: { s: LangStatus }) {
  const [busy, setBusy] = useState(false);
  const name = languageName(s.server);
  const act = async (f: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      notifyError(name, e);
    }
    await reloadLang();
    setBusy(false);
  };
  const install = async () => {
    const where = s.server === 'rust' ? tr('This changes your Rust toolchain:', '会改动你的 Rust 工具链：') : host ? tr("It goes into PeekIDE's folder on the server and nothing else there is changed:", '装进服务器上 PeekIDE 自己的目录，不改动其他东西：') : tr("It goes into the application's folder and nothing else on this computer is changed:", '装进本应用的目录，不改动电脑上的其他东西：');
    if (!(await confirm({ title: tr(`Install ${s.program}?`, `安装 ${s.program}？`), message: `${where}\n\n${s.plan}`, okText: tr('Install', '安装') }))) return false;
    return installServer(s);
  };
  const toggle = (enabled: boolean) =>
    act(async () => {
      if (enabled && !s.found && s.plan && !(await install())) return;
      await rpc('lang.setEnabled', { server: s.server, enabled, project: currentProject().id });
    });
  const sdk = s.lacks && declaredSdk(s.lacks)?.title;
  const lacks = s.lacks && (!s.found || s.lacks === 'jdk21') ? (LACKS()[s.lacks] ?? tr(`Needs ${sdk}. Add one on the SDK page`, `需要 ${sdk}，可以在“SDK”页添加`)) : null;
  return (
    <div className="lang-row">
      <Checkbox checked={s.enabled} disabled={busy || (!s.enabled && !!lacks)} onChange={(v) => void toggle(v)} comment={ABOUT()[s.server] ?? extText(declaredServer(s.server)?.about ?? '')}>{name}</Checkbox>
      <div className="lang-side">
        <span className={s.state === 'failed' ? 'set-error' : 'secondary'} {...tip(s.found?.path ?? '')}>
          {busy ? <Spinner /> : null} {[s.found ? `${[s.program, s.found.version].filter(Boolean).join(' ')} · ${SOURCE()[s.found.source]}` : `${s.program} · ${tr('not installed', '没有安装')}`, s.found && stateText(s), s.memory && size(s.memory)].filter(Boolean).join(' · ')}
        </span>
        <span className="lang-actions">
          {s.enabled && (s.state === 'failed' || s.state === 'ready' || s.state === 'busy') && <Button variant="link" disabled={busy} onClick={() => void act(() => rpc('lang.restart', { server: s.server }))}>{tr('Restart', '重新启动')}</Button>}
          {(s.state === 'ask' || s.state === 'denied') && <Button variant="link" disabled={busy} onClick={() => void act(() => allowServer(s, true))}>{tr('Use in This Project', '在此项目中使用')}</Button>}
          {s.enabled && ['idle', 'starting', 'busy', 'ready', 'failed'].includes(s.state) && <Button variant="link" disabled={busy} onClick={() => void act(() => allowServer(s, false))}>{tr('Not in This Project', '此项目不用')}</Button>}
          {s.enabled && !s.found && !lacks && s.plan && <Button variant="link" disabled={busy} onClick={() => void act(install)}>{tr('Install…', '安装…')}</Button>}
          {s.found?.source === 'app' && <Button variant="link" disabled={busy} onClick={() => void act(async () => { if (s.enabled) await rpc('lang.setEnabled', { server: s.server, enabled: false }); await rpc('lang.uninstall', { server: s.server }); })}>{tr('Remove', '移除')}</Button>}
        </span>
      </div>
      {lacks && <div className="lang-note">{lacks}</div>}
      {s.state === 'failed' && s.error && <pre className="lang-note set-error selectable">{s.error.message}</pre>}
    </div>
  );
}
