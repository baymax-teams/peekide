/** 主工具栏的运行控件：选择配置、运行、停止。 */
import { useRef, useState } from 'react';
import { runAction } from '@/actions/registry';
import type { RunItem } from '@/api/contract';
import { tr } from '@/i18n';
import { notifyError } from '@/state/notifications';
import { useProject } from '@/state/project';
import { useSettings } from '@/state/settings';
import { Icon, IconButton, MenuButtonPopup, tip } from '@/ui';
import type { MenuEntry } from '@/ui';
import { canDebug } from '@/features/debug/store';
import { editConfig } from './editor';
import { chooseConfig, chosenName, isLive, isRun, keepConfig, sessionOf, start, useRuns } from './store';
import { stateIcon, typeIcon } from './text';
import './run.css';

export function RunWidget() {
  const ref = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const { configs, sessions } = useRuns();
  const path = useProject((s) => s.project?.path);
  const name = useSettings((s) => chosenName(s.ui, path));
  const current = configs.find((c) => c.name === name) ?? configs[0];
  const session = current && sessionOf(sessions, current.id);
  const live = sessions.some(isLive);
  const running = !!session && isLive(session);
  const row = (c: RunItem): MenuEntry => {
    const s = sessionOf(sessions, c.id);
    return { text: c.name, icon: s && isLive(s) ? stateIcon(s) : typeIcon(c.type), checked: c === current, run: () => chooseConfig(c) };
  };
  const menu = (): MenuEntry[] => [
    ...configs.filter((c) => !c.temporary).map(row),
    // 从文件里直接运行留下的，跟正式的分开。
    ...(configs.some((c) => c.temporary) ? ['-', ...configs.filter((c) => c.temporary).map(row)] : []),
    configs.length > 0 && '-',
    { text: tr('Current File', '当前文件'), icon: 'run', disabled: false, run: () => void runAction('run.current') },
    current?.temporary && { text: tr(`Keep “${current.name}”`, `保留“${current.name}”`), icon: 'save', run: () => void keepConfig(current).catch((e) => notifyError(tr('Operation Failed', '操作失败'), e)) },
    { text: tr('Edit Configurations…', '编辑配置…'), icon: 'edit', run: () => editConfig(current?.id ?? null) },
  ];
  return (
    <div className="run-widget" data-run-widget>
      <button ref={ref} type="button" className="widget" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(true)} {...tip(tr('Select Run Configuration', '选择运行配置'))}>
        {current && <Icon name={running ? stateIcon(session) : typeIcon(current.type)} />}
        <span className="ellipsis">{current ? current.name : tr('Add Configuration…', '添加配置…')}</span>
        <Icon name="chevronDown" />
      </button>
      {open && <MenuButtonPopup anchor={ref.current!} items={menu} onClose={() => setOpen(false)} />}
      <IconButton size="large" icon={running && isRun(session) ? 'rerun' : 'run'} text={current ? tr(`Run “${current.name}”`, `运行“${current.name}”`) : tr('Run', '运行')} onClick={() => (current ? void start({ id: current.id }) : void editConfig(null))} />
      {current && canDebug(current) && <IconButton size="large" icon="debug" text={tr(`Debug “${current.name}”`, `调试“${current.name}”`)} checked={running && !isRun(session)} onClick={() => void start({ id: current.id }, { debug: true })} />}
      <IconButton size="large" icon="stopSquare" text={tr('Stop', '停止')} disabled={!live} onClick={() => runAction('run.stop')} />
    </div>
  );
}
