/**
 * 可选的项目标签：在同一个窗口里换项目时，顶上列出这个窗口开过的几个，点一下就换过去。
 * 换走的项目留在后台（见 state/project 的 swapProject），换回来时面板、文件、日志都还是原来的样子。
 * 默认不显示，在 设置 → 系统 → 打开另一个项目时 里选。
 */
import { create } from 'zustand';
import { pressed } from '@/actions/listKeys';
import { on, rpc } from '@/api/client';
import { without } from '@/host';
import { tr } from '@/i18n';
import { notifyError } from '@/state/notifications';
import { closeParked, isParked, useProject } from '@/state/project';
import { settled } from '@/state/settled';
import { setUiState, useSettings, getSettings } from '@/state/settings';
import { panelId } from '@/state/viewMode';
import { IconButton, confirm, cx, openMenuAt, tip } from '@/ui';
import { runActionLater } from './actions/util';
import { Avatar } from './Avatar';
import { displayPath, samePath } from './paths';
import { OPEN_WHERE, openProjectPath, reloadRecent, replaceProject, useOpening, useRecent } from './projects';
import { keepParkedTabs, mayDropTabs } from './tabs';
import { openWindow, setWindowProject } from './window';
import './projectTabs.css';

interface Item {
  id: string;
  path: string;
  name: string;
}
const KEY = 'shell.projectTabs';
const useItems = create<{ items: Item[] }>(() => ({ items: [] }));
const set = (items: Item[]) => {
  useItems.setState({ items });
  setUiState(KEY, items);
};
const enabled = () => !panelId && getSettings().ui[OPEN_WHERE] === 'tabs';

export function initProjectTabs() {
  if (panelId) return;
  // 只有应用刚启动、打开上次那个项目的窗口才接着用；另开的窗口从头开始。
  const first = !new URLSearchParams(window.location.search).has('project');
  if (first && enabled()) useItems.setState({ items: (getSettings().ui[KEY] as Item[] | undefined) ?? [] });
  const add = () => {
    const p = useProject.getState().project;
    const { items } = useItems.getState();
    if (p && !items.some((i) => i.id === p.id)) set([...items, { id: p.id, path: p.path, name: p.name }]);
  };
  useProject.subscribe((s, prev) => s.project?.id !== prev.project?.id && add());
  add();
  // 别的项目里的程序启动、结束、停在断点上了，标签上的小圆点要跟着变。
  const later = settled(() => reloadRecent().catch(() => {}), 300);
  const elsewhere = (e: { project: string }) => void (enabled() && e.project !== useProject.getState().project?.id && later());
  on('run.sessions', elsewhere);
  on('debug.changed', elsewhere);
}

const current = () => useProject.getState().project;
const guard = (p: Promise<unknown>) => void p.catch((e) => notifyError(tr('Operation Failed', '操作失败'), e));

/** 从这一排里拿掉。正开着的先换到旁边那个；终端会结束，运行中的程序不受影响。 */
async function close(i: Item): Promise<boolean> {
  const { items } = useItems.getState();
  const at = items.findIndex((x) => x.id === i.id);
  const rest = items.filter((x) => x.id !== i.id);
  if (current()?.id === i.id) {
    // 右边的先来，再是左边由近到远；目录已经没了的不算。
    const near = [...rest.slice(at), ...rest.slice(0, at).reverse()];
    await reloadRecent().catch(() => {});
    const gone = useRecent.getState().items.filter((r) => !r.exists);
    await replaceProject(near.map((x) => x.path).filter((p) => !gone.some((r) => samePath(r.path, p))));
    if (current()?.id === i.id) return false;
    set(rest);
    return true;
  }
  if (!(await mayDropTabs(i.id))) return false;
  // 列表可能是旧的：漏问一声就会把开着的终端关掉。
  await reloadRecent().catch(() => {});
  const { terminals = 0 } = useRecent.getState().items.find((r) => samePath(r.path, i.path)) ?? {};
  if (terminals) {
    const ok = await confirm({
      title: tr(`Close “${i.name}”`, `关闭“${i.name}”`),
      message: tr(`${terminals} terminal(s) of this project are still open and will be ended. Programs started with Run keep running.`, `它还有 ${terminals} 个终端开着，会一起结束。用“运行”启动的程序不受影响。`),
      okText: tr('Close', '关闭'),
      type: 'warning',
    });
    // 前面同意放弃的编辑收回来，不然它不再自动保存，下次关也不问。
    if (!ok) return keepParkedTabs(), false;
  }
  if (isParked(i.id)) {
    await closeParked(i.id);
    void setWindowProject(useProject.getState().project);
  }
  // 上次打开应用时留下的标签，这次还没点开过。
  else if (terminals) await rpc('terminal.closeAll', { project: i.id });
  set(rest);
  return true;
}
async function closeOthers(keep: Item) {
  for (const i of [...useItems.getState().items]) if (i.id !== keep.id && !(await close(i))) return;
}
async function moveToWindow(i: Item) {
  if (await close(i)) await openWindow(i.path);
}

/** 打开了这个设置，而且这个窗口里开过不止一个项目。 */
export function useProjectTabsShown(): boolean {
  const many = useItems((s) => s.items.length > 1);
  return useSettings((s) => s.ui[OPEN_WHERE] === 'tabs') && many;
}

export function ProjectTabs() {
  const items = useItems((s) => s.items);
  const project = useProject((s) => s.project);
  const recent = useRecent((s) => s.items);
  const opening = useOpening((s) => s.path);
  if (!project) return null;
  return (
    <div className="ptabs" role="tablist" aria-label={tr('Projects', '项目')} onKeyDown={(e) => {
      const step = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
      if (!step) return;
      e.preventDefault();
      const all = [...e.currentTarget.querySelectorAll<HTMLElement>('[role=tab]')];
      all[(all.indexOf(document.activeElement as HTMLElement) + step + all.length) % all.length]?.focus();
    }}>
      {items.map((i) => {
        // 点下去马上就有反应，内容随后换过来。
        const active = opening && items.some((x) => samePath(x.path, opening)) ? samePath(i.path, opening) : i.id === project.id;
        const r = recent.find((x) => samePath(x.path, i.path));
        const live = !active && !!(r?.runs || r?.terminals || r?.stopped);
        return (
          <div
            key={i.id} role="tab" aria-selected={active} tabIndex={active ? 0 : -1} className={cx('ptab', active && 'active')} {...tip(displayPath(i.path) + (live ? `\n${liveText(r)}` : ''))}
            onClick={() => guard(openProjectPath(i.path, 'this'))}
            onAuxClick={(e) => e.button === 1 && guard(close(i))}
            onKeyDown={(e) => {
              if (e.key === 'Enter' || e.key === ' ') guard(openProjectPath(i.path, 'this'));
              else if (pressed(e, 'list.delete')) guard(close(i));
              else return;
              e.preventDefault();
            }}
            onContextMenu={(e) => {
              e.preventDefault();
              openMenuAt({ left: e.clientX, right: e.clientX, top: e.clientY, bottom: e.clientY }, [
                !without('desktop') && { text: tr('Move to New Window', '移到新窗口'), run: () => guard(moveToWindow(i)) },
                { text: tr('Close', '关闭'), run: () => guard(close(i)) },
                { text: tr('Close Others', '关闭其他'), disabled: items.length < 2, run: () => guard(closeOthers(i)) },
              ], { gap: 0 });
            }}
          >
            <Avatar path={i.path} name={i.name} size={16} />
            <span className="ellipsis">{i.name}</span>
            {live && <span className={cx('project-live', !!r?.stopped && 'stopped')} />}
            <IconButton icon="closeSmall" size="small" tabIndex={-1} text={tr('Close', '关闭')} onClick={(e) => (e.stopPropagation(), guard(close(i)))} />
          </div>
        );
      })}
      <IconButton icon="add" text={tr('Open Another Project', '打开另一个项目')} onClick={(e) => openMenuAt(e.currentTarget, [
        ...recent.filter((r) => r.exists && !items.some((i) => samePath(i.path, r.path))).slice(0, 12).map((r) => ({ text: r.name, trailing: displayPath(r.path), run: () => guard(openProjectPath(r.path, 'this')) })),
        '-',
        { text: tr('Open…', '打开…'), icon: 'open', run: () => void runActionLater('project.open') },
      ])} />
    </div>
  );
}

/** 说明还有什么在跑。 */
export function liveText(r?: { runs?: number; terminals?: number; stopped?: number }): string {
  return [r?.stopped && tr('stopped at a breakpoint', '停在断点上'), r?.runs && tr(`${r.runs} running`, `${r.runs} 个程序在运行`), r?.terminals && tr(`${r.terminals} terminal(s) open`, `${r.terminals} 个终端开着`)].filter(Boolean).join(tr(', ', '，'));
}
