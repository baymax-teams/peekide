/** 单文件窗口：从文件管理器、其他工具打开零散文件时用。只有编辑器，写明文件属于哪个工程，点一下就换成打开工程。 */
import { useEffect, useState } from 'react';
import { rpc } from '@/api/client';
import { tr } from '@/i18n';
import { useLayout } from '@/state/layout';
import { Button, Icon, tip } from '@/ui';
import { MainMenuButton } from './MainMenuButton';
import { hasSystemMenu } from '@/platform';
import { fileOf, switchToProject } from '../loose';
import { displayPath, joinPath } from '../paths';
import { setWindowTitle } from '../window';
import { EditorArea } from './EditorArea';
import { TitleBar } from './MainToolbar';
import { StatusBar } from './StatusBar';
import './shell.css';

interface Owner {
  path: string;
  name: string;
}

export function FileWindow() {
  const active = useLayout((s) => s.editors.find((e) => e.id === s.activeEditor));
  const file = active && fileOf(active);
  const path = file && joinPath(file.root, file.path);
  const [owner, setOwner] = useState<Owner | null>(null);
  useEffect(() => {
    setWindowTitle(active ? active.title : 'PeekIDE');
    setOwner(null);
    if (!path) return;
    let live = true;
    rpc('project.enclosing', { path }).then((o) => live && setOwner(o), () => {});
    return () => {
      live = false;
    };
  }, [path, active?.title]);
  return (
    <div className="shell shell-files">
      <TitleBar>
        {!hasSystemMenu && <MainMenuButton />}
        <span className="files-path ellipsis" {...tip(path ? displayPath(path) : '')}>{file ? displayPath(file.root) : 'PeekIDE'}</span>
        <span className="titlebar-space" />
        {owner && (
          <Button variant="link" className="files-owner" onClick={() => void switchToProject(owner.path)} {...tip(displayPath(owner.path))}>
            <Icon name="folder" /> {tr(`Open project “${owner.name}”`, `打开项目“${owner.name}”`)}
          </Button>
        )}
      </TitleBar>
      <div className="files-body"><EditorArea style={{ flex: 1 }} /></div>
      <StatusBar />
    </div>
  );
}
