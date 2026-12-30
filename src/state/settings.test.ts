import { beforeEach, expect, it, vi } from 'vitest';

const rpc = vi.hoisted(() => vi.fn());
vi.mock('@/api/client', () => ({ rpc, on: () => () => {} }));
const { getSettings, patchSettings, setUiState, useSettingsStore } = await import('./settings');

/** 后端：深合并，null 删除。 */
let saved: any;
beforeEach(() => {
  vi.useFakeTimers();
  saved = { appearance: { language: 'en' }, ui: {} };
  useSettingsStore.setState({ settings: structuredClone(saved) });
  rpc.mockImplementation(async (_cmd: string, { patch }: any) => {
    for (const [k, v] of Object.entries(patch.ui ?? {})) if (v === null) delete saved.ui[k]; else saved.ui[k] = v;
    return structuredClone(saved);
  });
});

it('刚在别处记下、还没写盘的一项，在设置里改了，以后改的为准', async () => {
  setUiState('close', 'stop');
  setUiState('width', 3);
  await patchSettings({ ui: { close: 'always' } } as any);
  expect(getSettings().ui).toEqual({ close: 'always', width: 3 });
  await vi.advanceTimersByTimeAsync(1000);
  expect(getSettings().ui).toEqual({ close: 'always', width: 3 });
  expect(saved.ui).toEqual({ close: 'always', width: 3 });
});
