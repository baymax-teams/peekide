import { useCallback, useEffect, useState } from 'react';
import { toRpcError } from '@/api/client';
import { errorMessage } from '@/api/errorMessage';
import { lang, tr } from '@/i18n';
import { useProject } from '@/state/project';
import { useSettingsStore } from '@/state/settings';
import { DialogHost, Spinner } from '@/ui';
import { ErrorBoundary, Failure } from './ErrorBoundary';
import { bootstrap } from './bootstrap';
import { useLoose } from './loose';
import { usePanelReady } from './panelWindows';
import { useOpening } from './projects';
import { panelId } from '@/state/viewMode';
import { MainWindow } from './shell/MainWindow';
import { FileWindow } from './shell/FileWindow';
import { PanelWindow } from './shell/PanelWindow';
import { TitleBar } from './shell/MainToolbar';
import { useSlot } from './slots';
import './App.css';

export function App() {
  const [state, setState] = useState<'loading' | 'ready' | { error: string }>('loading');
  const start = useCallback(() => {
    setState('loading');
    bootstrap().then(() => setState('ready'), (e) => setState({ error: errorMessage(toRpcError(e)) }));
  }, []);
  useEffect(start, [start]);
  // 设置就绪后即可显示界面（打开项目的进度、确认框都依赖它）。
  const loaded = useSettingsStore((s) => !!s.settings);
  useSettingsStore((s) => s.settings?.appearance.language);
  if (typeof state === 'object') return <div className="app-frame"><TitleBar /><Failure title={tr('SlimStudio could not start', 'SlimStudio 无法启动')} message={state.error} retry={start} /></div>;
  if (!loaded) return <Loading />;
  // tr() 在渲染时取值，换语言后整树重建即可全部刷新；状态都在 store 里，不会丢失。
  // 对话框不在其内：填了一半的内容只在它自己手里，另一个窗口换语言不能把没做完的合并丢掉。
  return (
    <>
      <ErrorBoundary key={lang()}>
        <Content ready={state === 'ready'} />
        <Overlay />
      </ErrorBoundary>
      <ErrorBoundary>
        <DialogHost />
      </ErrorBoundary>
    </>
  );
}

function Loading({ text }: { text?: string }) {
  return (
    <div className="app-frame">
      <TitleBar />
      <div className="app-loading" role="status"><Spinner /> {text}</div>
    </div>
  );
}

function Content({ ready }: { ready: boolean }) {
  const project = useProject((s) => s.project);
  const opening = useOpening((s) => s.path);
  const Welcome = useSlot('welcomeScreen');
  const handed = usePanelReady();
  const loose = useLoose((s) => s.on);
  if (panelId) return project && handed ? <PanelWindow id={panelId} /> : <Loading />;
  if (project) return <MainWindow key={project.id} />;
  if (loose && ready) return <FileWindow />;
  if (!ready || opening) return <Loading text={opening ? tr('Opening project…', '正在打开项目…') : undefined} />;
  return Welcome ? <Welcome /> : null;
}

function Overlay() {
  const Slot = useSlot('overlay');
  return Slot ? <ErrorBoundary compact><Slot /></ErrorBoundary> : null;
}
