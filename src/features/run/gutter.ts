/** 行号旁的运行按钮，以及文件右键菜单里的“运行”。 */
import { useEffect, useMemo, useState } from 'react';
import { rpc } from '@/api/client';
import type { FileId, RunConfig } from '@/api/contract';
import { addFileGutter, addFileMenu } from '@/app/fileHooks';
import type { FileContext } from '@/app/fileHooks';
import { tr } from '@/i18n';
import { maybeRunnable } from '@/state/extensions';
import { useLanguagesOff } from '@/state/languages';
import { notifyError } from '@/state/notifications';
import { currentProject, useProject } from '@/state/project';
import { openMenuAt } from '@/ui';
import type { GutterSlot } from '@/ui/editor';
import { canDebug } from '@/features/debug/store';
import { editConfig } from './editor';
import { start } from './store';

type Found = { line: number; config: Omit<RunConfig, 'id'> };

const CANDIDATE = /(\.(java|kt|py|go|rs)|\.(test|spec)\.[cm]?[jt]sx?|(^|\/)__tests__\/.*\.[cm]?[jt]sx?|(^|\/)package\.json)$/i;
/** 文件树里值得问一句“能不能运行”的类型。 */
const RUNNABLE = /\.(java|kt|py|go|rs|js|mjs|cjs|ts|mts|cts|jar|sh|bat|cmd|ps1)$/i;

function useRunGutter({ file, rev, text }: FileContext): GutterSlot | null {
  const off = useLanguagesOff();
  const project = useProject((s) => s.project?.id);
  const [found, setFound] = useState<Found[]>([]);
  const on = !rev && !!project && (CANDIDATE.test(file.path) || maybeRunnable(file.path));
  useEffect(() => {
    if (!on) return setFound([]);
    let live = true;
    // 打字时不必每次都问。
    const t = setTimeout(() => {
      rpc('run.gutter', { project: project!, file, text }).then((r) => live && setFound((old) => (JSON.stringify(old) === JSON.stringify(r) ? old : r)), () => {});
    }, 300);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [on, project, file.root, file.path, text, off]);
  return useMemo(() => {
    if (!found.length) return null;
    const at = new Map(found.map((f) => [f.line, f.config]));
    return {
      id: 'run',
      width: 16,
      cell: (line) => {
        const c = at.get(line);
        return c ? { key: `run:${c.name}`, icon: 'runGutter', title: tr(`Run “${c.name}”`, `运行“${c.name}”`), role: 'button', className: 'run-gutter' } : null;
      },
      onClick: ({ line, event }) => {
        const c = at.get(line);
        if (!c) return;
        openMenuAt({ left: event.clientX, right: event.clientX, top: event.clientY, bottom: event.clientY }, [
          { text: tr(`Run “${c.name}”`, `运行“${c.name}”`), icon: 'run', run: () => void start({ config: c, keep: true }) },
          canDebug(c) && { text: tr(`Debug “${c.name}”`, `调试“${c.name}”`), icon: 'debug', run: () => void start({ config: c, keep: true }, { debug: true }) },
          { text: tr('Save as Configuration…', '保存为配置…'), icon: 'save', run: () => editConfig(null, { ...c, id: '' } as RunConfig) },
        ]);
      },
    } satisfies GutterSlot;
  }, [found]);
}

async function runFile(file: FileId) {
  try {
    const config = await rpc('run.forFile', { project: currentProject().id, file });
    if (config) await start({ config, keep: true });
    else notifyError(tr('Cannot Run', '无法运行'), new Error(tr(`“${file.path}” has no entry point`, `“${file.path}”没有可以运行的入口`)));
  } catch (e) {
    notifyError(tr('Cannot Run', '无法运行'), e);
  }
}

export function registerRunGutter() {
  addFileGutter(useRunGutter);
  addFileMenu((files) => {
    const [f] = files;
    if (files.length !== 1 || f.isDirectory || !(RUNNABLE.test(f.path) || maybeRunnable(f.path))) return [];
    const name = f.path.split('/').pop();
    return [{ text: tr(`Run “${name}”`, `运行“${name}”`), icon: 'run', run: () => runFile(f) }, '-'];
  });
}
