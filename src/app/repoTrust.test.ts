import { afterEach, expect, it, vi } from 'vitest';

afterEach(() => {
  document.head.innerHTML = '';
  vi.restoreAllMocks();
});

/** 项目打开期间发现一个自带命令的仓库，返回弹出的通知。 */
async function found(without: string[]) {
  vi.resetModules();
  document.head.innerHTML = `<meta name="peekide-host" content='${JSON.stringify({ base: '/x', platform: 'linux', without })}'>`;
  const { useNotifications } = await import('@/state/notifications');
  const { useProject } = await import('@/state/project');
  const { initTrustWatch, withTrust } = await import('./repoTrust');
  initTrustWatch();
  useProject.setState({ project: { id: 'p', path: '/p', roots: [], untrustedRoots: [{ root: '/p/lib', fingerprint: 'f', items: [] }] } as never });
  return { note: useNotifications.getState(), withTrust };
}

it('没有权限信任的人看不到“查看…”，也不会被问要不要信任', async () => {
  const { note, withTrust } = await found(['trust']);
  const text = JSON.stringify(note);
  expect(text).toContain('/p/lib');
  expect(text).toContain('administrator');
  expect(text).not.toContain('Review…');
  await expect(withTrust(async () => { throw { code: 'untrustedConfig', message: 'x', details: { repositories: [] } }; })).rejects.toMatchObject({ code: 'untrustedConfig' });
}, 20000);

it('平时照常给“查看…”', async () => {
  const text = JSON.stringify((await found([])).note);
  expect(text).toContain('Review…');
  expect(text).not.toContain('administrator');
}, 20000);
