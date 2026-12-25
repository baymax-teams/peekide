/** 本机 SDK 列表的前端镜像。首次用到时载入，变化后自动更新。 */
import { useEffect } from 'react';
import { create } from 'zustand';
import { on, rpc, toRpcError } from '@/api/client';
import type { ResolvedSdk, SdkKind, SdkList } from '@/api/contract';
import { useProject } from '@/state/project';

interface State extends SdkList {
  loaded: boolean;
  busy: boolean;
  error: string | null;
  resolved: ResolvedSdk[];
  choices: Partial<Record<SdkKind, string>>;
}

export const useSdks = create<State>(() => ({ sdks: [], defaults: {}, loaded: false, busy: false, error: null, resolved: [], choices: {} }));

let started = false;

async function load(cmd: 'sdk.list' | 'sdk.scan') {
  useSdks.setState({ busy: true, error: null });
  try {
    const list = await rpc(cmd, {});
    const project = useProject.getState().project;
    const mine = project ? await rpc('sdk.project', { project: project.id }) : { resolved: [], choices: {} };
    useSdks.setState({ ...list, ...mine, loaded: true });
  } catch (e) {
    useSdks.setState({ error: toRpcError(e).message });
  } finally {
    useSdks.setState({ busy: false });
  }
}

export const rescanSdks = () => load('sdk.scan');

/** 需要 SDK 列表的组件调用。 */
export function useSdkList() {
  const project = useProject((s) => s.project?.id);
  useEffect(() => {
    if (!started) {
      started = true;
      let timer: ReturnType<typeof setTimeout> | undefined;
      on('sdk.changed', () => {
        clearTimeout(timer);
        timer = setTimeout(() => void load('sdk.list'), 50);
      });
    }
    void load('sdk.list');
  }, [project]);
  return useSdks();
}
