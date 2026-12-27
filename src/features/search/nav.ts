/** 浏览位置的前进与后退：跳转之前记下从哪里来。 */
import type { FileId } from '@/api/contract';
import { FileTab } from '@/features/history/FileTab';
import { openFiles } from '@/features/history/target';
import { services } from '@/services';
import { fileKey } from '@/state/changes';
import { useLayout } from '@/state/layout';
import { useProject } from '@/state/project';

export interface Place {
  file: FileId;
  line: number;
  /** 项目之外的文件，只能看。 */
  external?: boolean;
}
const LIMIT = 100;
/** 同一个文件里相距不远的算同一处。 */
const near = (a: Place, b: Place) => fileKey(a.file) === fileKey(b.file) && Math.abs(a.line - b.line) < 8;

/** 纯数据结构，便于测试。 */
export class NavHistory {
  private back: Place[] = [];
  private forward: Place[] = [];

  /** 离开 from 去别处。 */
  leave(from: Place) {
    const last = this.back[this.back.length - 1];
    if (last && near(last, from)) this.back.pop();
    this.back = [...this.back, from].slice(-LIMIT);
    this.forward = [];
  }
  canGo = (dir: 1 | -1) => (dir < 0 ? this.back : this.forward).length > 0;
  go(dir: 1 | -1, now: Place | null): Place | null {
    const [src, dst] = dir < 0 ? [this.back, this.forward] : [this.forward, this.back];
    let to = src.pop();
    // 就在当前位置的没有意义，再往前一处。
    while (to && now && near(to, now)) to = src.pop();
    if (to && now) dst.push(now);
    return to ?? null;
  }
  clear() {
    this.back = [];
    this.forward = [];
  }
}

const history = new NavHistory();
let moving = false;

const placeOf = (id: string | null): Place | null => {
  const tab = useLayout.getState().editors.find((e) => e.id === id);
  if (tab?.component !== FileTab || tab.props.rev) return null;
  const { root, path } = tab.props.file as FileId;
  return { file: { root, path }, line: openFiles.get(tab.id)?.handle?.cursorLine() ?? 0, external: tab.props.external };
};
export const here = () => placeOf(useLayout.getState().activeEditor);

/** 打开文件的某处，并能用“后退”回来。 */
export function jump(file: FileId, line?: number, column?: number, external?: boolean) {
  const from = here();
  if (from) history.leave(from);
  moving = true;
  services.openFile({ ref: { kind: 'worktree', ...file }, line, column, external });
  moving = false;
}

export const canNavigate = (dir: 1 | -1) => history.canGo(dir);
export function navigate(dir: 1 | -1) {
  const to = history.go(dir, here());
  if (!to) return;
  moving = true;
  services.openFile({ ref: { kind: 'worktree', ...to.file }, line: to.line, external: to.external });
  moving = false;
}

export function trackPlaces() {
  let last: Place | null = null;
  let id: string | null = null;
  let project: string | undefined;
  useLayout.subscribe((s) => {
    const p = useProject.getState().project?.id;
    if (p !== project) {
      project = p;
      history.clear();
    }
    if (s.activeEditor === id) return;
    // 切换标签也算离开；标签还没卸载，光标位置取得到。
    if (!moving && last) history.leave(placeOf(id) ?? last);
    id = s.activeEditor;
    last = placeOf(id);
  });
}
