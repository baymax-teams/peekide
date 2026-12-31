/** 登记补全、悬停说明与状态栏提示；打开文件时提前启动对应的语言服务器。 */
import { ViewPlugin } from '@codemirror/view';
import { useMemo } from 'react';
import { rpc } from '@/api/client';
import type { FileId } from '@/api/contract';
import { addFileExtension } from '@/app/fileHooks';
import { registerSlot } from '@/app/slots';
import { semantic } from '@/features/editing/extension';
import { useLanguagesOff } from '@/state/languages';
import { useProject } from '@/state/project';
import { LangProgress } from './LangProgress';
import { semanticSource } from './complete';
import { langHover } from './hover';
import { MAX_DOC, askConsent, inferable, initLang, placeAt, served, serverOf, useLang } from './store';

/** 文件打开着的时候让服务器知道它；关掉时释放。 */
const attach = (file: FileId) =>
  ViewPlugin.define((view) => {
    /** 告诉了哪个项目的服务器。关掉时可能已经换到别的项目了。 */
    let told: string | undefined;
    const tell = () => {
      askConsent(file.path);
      const project = useProject.getState().project?.id;
      if (told || !project || !served(file.path) || view.state.doc.length > MAX_DOC) return;
      told = project;
      void rpc('lang.open', placeAt(file, view.state, 0)).catch(() => {});
    };
    const off = useLang.subscribe(tell);
    queueMicrotask(tell);
    return {
      destroy() {
        off();
        if (told) void rpc('lang.close', { project: told, file }).catch(() => {});
      },
    };
  });

addFileExtension(({ file, rev }) => {
  const off = useLanguagesOff();
  return useMemo(() => {
    if (rev || (!inferable(file.path) && !serverOf(file.path))) return null;
    const f = { root: file.root, path: file.path };
    return [semantic.of(semanticSource(f)), langHover(f), attach(f)];
  }, [file.root, file.path, rev, off]);
});
registerSlot('statusItem', LangProgress);
initLang();
