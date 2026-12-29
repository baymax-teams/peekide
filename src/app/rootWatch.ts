/** 打开的项目中出现新的 Git 根时提示：自动映射时告知已加入，手动映射时询问是否登记。 */
import { on, rpc } from '@/api/client';
import type { ProjectInfo } from '@/api/contract';
import { tr } from '@/i18n';
import { services } from '@/services';
import { notify, removeNotification } from '@/state/notifications';
import { useProject } from '@/state/project';
import { getSettings, setUiState } from '@/state/settings';
import { displayPath } from './paths';
import { withTrust } from './repoTrust';

const FOUND = 'git.rootsFound';
const storeKey = (p: ProjectInfo) => `ignoredRoots:${p.path}`;
/** 用户选择忽略的根；它们仍出现在设置的“未登记的根”中，只是不再提示。 */
const ignoredRoots = (p: ProjectInfo) => (getSettings().ui[storeKey(p)] as string[] | undefined) ?? [];

export function ignoreRoots(p: ProjectInfo, add: string[], remove: string[] = []) {
  const old = ignoredRoots(p);
  const next = [...new Set([...old, ...add])].filter((r) => !remove.includes(r));
  if (next.length !== old.length || add.length || remove.length) setUiState(storeKey(p), next.length ? next : undefined);
}

/** 项目内的根用相对路径，多个根一眼可辨。 */
const shortPath = (p: ProjectInfo, r: string) => (r.length > p.path.length + 1 && r.startsWith(p.path) ? displayPath(r.slice(p.path.length + 1)) : displayPath(r));

function offer(p: ProjectInfo, found: string[]) {
  const many = found.length > 1;
  notify({
    key: FOUND,
    suggestion: true,
    title: many ? tr('Git Repositories Found', '发现 Git 仓库') : tr('Git Repository Found', '发现 Git 仓库'),
    content: found.map((r) => shortPath(p, r)).join('\n'),
    actions: [
      { text: tr('Enable Integration', '启用集成'), run: async () => {
        // 期间映射可能已改变，以当前登记的为准。
        const cur = useProject.getState().project;
        if (cur?.id === p.id) await withTrust(() => rpc('project.setRoots', { project: p.id, roots: [...new Set([...cur.roots, ...cur.dubiousRoots, ...found])] }));
      } },
      { text: tr('Configure…', '配置…'), run: () => services.openSettings('mappings') },
      { text: tr('Ignore', '忽略'), run: () => ignoreRoots(p, found) },
    ],
  });
}

/** 监视数、监视器数各有上限，一起调高；写进文件，重启电脑后仍有效。 */
const RAISE = "printf 'fs.inotify.max_user_watches=524288\\nfs.inotify.max_user_instances=512\\n' | sudo tee /etc/sysctl.d/90-inotify.conf && sudo sysctl --system";

export const tellWatchLimit = () =>
  notify({
    key: 'watchLimit', type: 'warning', dontShowAgain: 'watchLimit',
    title: tr('Changes Made Elsewhere May Show Up Late', '在别处做的改动可能晚一点才显示'),
    content: tr('Linux ran out of file watches, so files are checked once a minute. Run the command in a terminal, then open the project again.', 'Linux 的文件监视名额用完了，改为每分钟检查一次。复制命令到终端执行，再重新打开项目即可恢复。') + `\n${RAISE}`,
    actions: [{ text: tr('Copy Command', '复制命令'), keepOpen: true, run: () => services.copyToClipboard(RAISE) }],
  });

export function initRootWatch() {
  on('project.watchLimit', tellWatchLimit);
  let offered = '';
  useProject.subscribe((s, prev) => {
    const p = s.project;
    if (!p || p === prev.project) return;
    const same = prev.project?.id === p.id ? prev.project : null;
    const found = (p.unregisteredRoots ?? []).filter((r) => !ignoredRoots(p).includes(r));
    const id = `${p.id}\n${found.join('\n')}`;
    if (found.length && id !== offered) offer(p, found);
    else if (!found.length) removeNotification(FOUND);
    offered = found.length ? id : '';
    if (!same || p.manualRoots || same.manualRoots) return;
    const added = p.roots.filter((r) => !same.roots.includes(r) && !same.dubiousRoots.includes(r));
    if (added.length) {
      const list = added.map((r) => shortPath(p, r)).join('\n');
      notify({ key: 'git.rootsAdded', title: tr('Git Integration Enabled', '已启用 Git 集成'), content: added.length > 1 ? tr(`Added Git roots:\n${list}`, `已添加 Git 根：\n${list}`) : tr(`Added Git root: ${list}`, `已添加 Git 根：${list}`), actions: [{ text: tr('Configure…', '配置…'), run: () => services.openSettings('mappings') }] });
    }
  });
}
