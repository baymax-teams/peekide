/** 登记补全、悬停说明与状态栏提示；打开文件时提前启动对应的语言服务器。 */
import { ViewPlugin } from '@codemirror/view';
import { useMemo } from 'react';
import { rpc } from '@/api/client';
import type { FileId } from '@/api/contract';
import { addFileExtension } from '@/app/fileHooks';
import { registerSlot } from '@/app/slots';
import { semantic } from '@/features/editing/extension';
import { useProject } from '@/state/project';
import { LangProgress } from './LangProgress';
import { semanticSource } from './complete';
import { langHover } from './hover';
import { MAX_DOC, askConsent, inferable, initLang, placeAt, served, useLang } from './store';

/** 文件打开着的时候让服务器知道它；关掉时释放。 */
const attach = (file: FileId) =>
  ViewPlugin.define((view) => {
    let told = false;
    const tell = () => {
      askConsent(file.path);
      if (told || !served(file.path) || view.state.doc.length > MAX_DOC || !useProject.getState().project) return;
      told = true;
      void rpc('lang.open', placeAt(file, view.state, 0)).catch(() => {});
    };
    const off = useLang.subscribe(tell);
    queueMicrotask(tell);
    return {
      destroy() {
        off();
        const project = useProject.getState().project?.id;
        if (told && project) void rpc('lang.close', { project, file }).catch(() => {});
      },
    };
  });

addFileExtension(({ file, rev }) =>
  useMemo(() => {
    if (rev || !inferable(file.path)) return null;
    const f = { root: file.root, path: file.path };
    return [semantic.of(semanticSource(f)), langHover(f), attach(f)];
  }, [file.root, file.path, rev]),
);
registerSlot('statusItem', LangProgress);
initLang();
