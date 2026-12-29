import { useCallback, useEffect, useRef } from 'react';
import type { CSSProperties, PointerEvent as ReactPointerEvent } from 'react';
import { tr } from '@/i18n';
import { useLayout } from '@/state/layout';
import { useProject } from '@/state/project';
import { setUiState, useSettings, useUiState } from '@/state/settings';
import { useToolWindows } from '@/state/toolWindows';
import { isDocked, useViewModes } from '@/state/viewMode';
import { projectColor } from '../projectIdentity';
import { DEFAULT_WEIGHT, SIZE_KEY, clampWeight } from '../toolWindows';
import type { Edge } from '../toolWindows';
import { useWindowState } from '../window';
import { EditorArea } from './EditorArea';
import { ProjectTabs } from '../projectTabs';
import { MainToolbar } from './MainToolbar';
import { StatusBar } from './StatusBar';
import { Stripe } from './Stripe';
import { RegisteredToolWindow } from './ToolWindows';
import './shell.css';

/**
 * 主窗口。各岛屿固定挂在同一个网格里，只改轨道尺寸与显示状态：
 * 切换编辑器、隐藏或最大化工具窗口时内容不会重新挂载，日志滚动位置与未保存内容得以保留。
 */
export function MainWindow() {
  const project = useProject((s) => s.project)!;
  const color = useSettings((s) => projectColor(project.path, s.ui));
  const focused = useWindowState((s) => s.focused);
  const [tint] = useUiState('shell.projectColors', false);
  const root = useRef<HTMLDivElement>(null);
  // 区分色的中心对准项目头像。
  useEffect(() => {
    const avatar = root.current?.querySelector('[data-project-widget] .avatar');
    if (avatar) {
      const r = avatar.getBoundingClientRect();
      root.current!.style.setProperty('--project-x', `${Math.round(r.left + r.width / 2)}px`);
    }
  });
  return (
    <div className="shell" ref={root}>
      {tint && <div className="shell-tint" data-project-color={color} data-inactive={!focused || undefined} />}
      <MainToolbar />
      <ProjectTabs />
      <div className="shell-body">
        <Stripe side="left" />
        <Islands />
        <Stripe side="right" />
      </div>
      <StatusSlot />
    </div>
  );
}

function StatusSlot() {
  const [visible] = useUiState('shell.statusBar', true);
  return visible ? <StatusBar /> : <div className="shell-bottom" />;
}

const pct = (w: number) => `${(w * 100).toFixed(3)}%`;

function Islands() {
  const visible = useLayout((s) => s.visible);
  const maximized = useLayout((s) => s.maximized);
  const hasEditors = useLayout((s) => s.editors.length > 0);
  const [leftWeight] = useUiState(SIZE_KEY.left, DEFAULT_WEIGHT.left);
  const [rightWeight] = useUiState(SIZE_KEY.right, DEFAULT_WEIGHT.right);
  const [bottomWeight] = useUiState(SIZE_KEY.bottom, DEFAULT_WEIGHT.bottom);
  const grid = useRef<HTMLDivElement>(null);

  const windows = useToolWindows();
  const modeOf = useViewModes();
  // 最大化的窗口在换到另一种项目后可能不再可用。
  const full = maximized && windows.some((d) => d.id === maximized) ? maximized : null;
  const shown = (edge: Edge) => windows.find((d) => d.edge === edge && (full ? d.id === full : visible[d.id] && isDocked(modeOf(d.id))));
  const [left, right, bottom] = [shown('left'), shown('right'), shown('bottom')];
  const editor = !full && (hasEditors || !bottom?.fill);
  const both = !!bottom && editor;

  const style: CSSProperties = full
    ? { gridTemplateColumns: 'minmax(0, 1fr)', gridTemplateRows: 'minmax(0, 1fr)' }
    : {
        gridTemplateColumns: `${left ? `minmax(200px, ${pct(leftWeight)}) var(--gap-island)` : '0 0'} minmax(0, 1fr) ${right ? `var(--gap-island) minmax(200px, ${pct(rightWeight)})` : '0 0'}`,
        gridTemplateRows: both ? `minmax(0, 1fr) var(--gap-island) minmax(100px, ${pct(bottomWeight)})` : editor ? 'minmax(0, 1fr) 0 0' : '0 0 minmax(0, 1fr)',
      };
  const at = (col: string, row: string, shown: boolean): CSSProperties => ({ gridColumn: full ? '1' : col, gridRow: full ? '1' : row, display: shown ? undefined : 'none' });
  const PLACE: Record<Edge, [string, string]> = { left: ['1', '1 / 4'], right: ['5', '1 / 4'], bottom: ['3', '3'] };
  return (
    <div className="islands" ref={grid} style={style}>
      {windows.map((d) => {
        // 在独立窗口里的，这边不留着，免得两边各查各的。
        if (modeOf(d.id) === 'window') return null;
        const over = !full && !isDocked(modeOf(d.id));
        // 浮着的不进网格，位置由它自己决定；换模式时仍是同一个元素，内容不重新加载。
        if (over) return <RegisteredToolWindow key={d.id} def={d} shown={!!visible[d.id]} style={visible[d.id] ? {} : { display: 'none' }} />;
        const on = d === left || d === right || d === bottom;
        return <RegisteredToolWindow key={d.id} def={d} shown={on} style={at(...PLACE[d.edge], on)} />;
      })}
      {left && !full && <Sash edge="left" grid={grid} style={{ gridColumn: '2', gridRow: '1 / 4' }} />}
      <EditorArea style={at('3', '1', editor)} />
      {both && <Sash edge="bottom" grid={grid} style={{ gridColumn: '3', gridRow: '2' }} />}
      {right && !full && <Sash edge="right" grid={grid} style={{ gridColumn: '4', gridRow: '1 / 4' }} />}
    </div>
  );
}

/** 岛屿之间的空隙即分隔条。拖动时直接改内联尺寸，松手后再写入设置。 */
function Sash({ edge, grid, style }: { edge: Edge; grid: React.RefObject<HTMLDivElement | null>; style: CSSProperties }) {
  const [weight] = useUiState(SIZE_KEY[edge], DEFAULT_WEIGHT[edge]);
  const apply = useCallback((w: number) => setUiState(SIZE_KEY[edge], clampWeight(w)), [edge]);
  const vertical = edge !== 'bottom';
  const down = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    const box = grid.current!.getBoundingClientRect();
    // 起点取实际尺寸：轨道可能已被最小宽度撑大。
    const near = el.getBoundingClientRect();
    const start = edge === 'left' ? near.left - box.left : edge === 'right' ? box.right - near.right : box.bottom - near.bottom;
    const total = vertical ? box.width : box.height;
    const from = vertical ? e.clientX : e.clientY;
    let next = start;
    let frame = 0;
    const move = (ev: PointerEvent) => {
      const d = (vertical ? ev.clientX : ev.clientY) - from;
      next = Math.max(vertical ? 200 : 100, Math.min(total * 0.85, start + (edge === 'left' ? d : -d)));
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => apply(next / total));
    };
    const up = () => {
      cancelAnimationFrame(frame);
      if (next !== start) apply(next / total);
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('pointercancel', up);
    };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
    el.addEventListener('pointercancel', up);
  };
  return (
    <div
      className={vertical ? 'sash sash-v' : 'sash sash-h'}
      style={style}
      role="separator"
      aria-orientation={vertical ? 'vertical' : 'horizontal'}
      aria-valuenow={Math.round(weight * 100)}
      aria-label={tr('Resize tool window', '调整工具窗口大小')}
      onPointerDown={down}
      onDoubleClick={() => setUiState(SIZE_KEY[edge], undefined)}
    />
  );
}
