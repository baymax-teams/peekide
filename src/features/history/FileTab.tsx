/** 编辑区的文件标签：工作区文件可编辑，历史版本只读；两者都能显示注解。 */
import { EditorView } from '@codemirror/view';
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { MouseEvent as ReactMouseEvent, ReactNode } from 'react';
import { formatShortcut } from '@/actions/registry';
import { rpc, toRpcError } from '@/api/client';
import type { ContentPayload, EolKind, FileId } from '@/api/contract';
import { fileMenuParts, previewFor, useFileExtensions, useFileGutters } from '@/app/fileHooks';
import type { FileContext, FilePreview } from '@/app/fileHooks';
import { useLoose } from '@/app/loose';
import { editEntries } from '@/app/menu';
import { useEditorStatus, useFocusOnActivate, useTabActive } from '@/app/toolWindowContext';
import { without } from '@/host';
import { tr } from '@/i18n';
import { isMac } from '@/platform';
import { services } from '@/services';
import { ListConflictBanner } from '@/features/commit/ListConflictBanner';
import { useSettings, useUiState } from '@/state/settings';
import { Banner, EmptyState, IconButton, Spinner, Splitter, openContextMenu, openMenuAt } from '@/ui';
import type { MenuEntry } from '@/ui';
import { CodeEditor } from '@/ui/editor';
import type { CodeEditorHandle, LineStatusOptions, LineStatusRange } from '@/ui/editor';
import { currentWork, lineStatusField, rollbackStatuses, statusesInSelection } from '@/ui/editor/lineStatus';
import { createAnnotateGutter, pointRect } from './annotateGutter';
import type { AnnotateGutter } from './annotateGutter';
import { isEditable, openDocument } from './fileDocument';
import { fileCommand, gitSubmenu } from './fileMenu';
import { fileName, shortHash } from './format';
import { displayPath, openFile } from './open';
import { openFiles, selectedLines } from './target';
import type { FileTarget } from './target';
import { moveLinesDialog, useLineStatus } from './useLineStatus';
import type { StatusData } from './lineStatusModel';
import './history.css';

export interface FileTabProps {
  id: string;
  file: FileId;
  /** 只读查看的版本；缺省为工作区文件。 */
  rev?: string;
  /** 项目之外的文件（标准库、依赖包），只能看。 */
  external?: boolean;
  /** 跳转请求；request 变化时执行一次。 */
  go?: { line: number; column?: number; request: number };
  /** 每次打开都不同：标签已存在时也要把焦点移进编辑器。 */
  focus?: number;
  annotate?: number;
}

export function FileTab(p: FileTabProps) {
  return <div className="hist-tab">{p.rev ? <RevisionFile key={p.id} {...p} rev={p.rev} /> : <WorktreeFile key={p.id} {...p} />}</div>;
}

function WorktreeFile(p: FileTabProps) {
  const doc = useMemo(() => openDocument(p.file), [p.id]);
  const { disk, text, error, conflict } = doc.use();
  const status = useLineStatus(doc);
  const active = useTabActive();
  useEffect(() => {
    if (!active) void doc.save();
  }, [active, doc]);
  if (!disk) return error ? <LoadError error={error} retry={() => void doc.load()} /> : <Loading />;
  const showDifference = () =>
    services.openDiff({
      key: `memory-diff:${p.id}`,
      title: fileName(p.file.path),
      index: 0,
      files: [{
        ...p.file, status: 'modified',
        left: { ref: { kind: 'text', text: conflict!.text, name: p.file.path }, title: tr('File system content', '文件系统内容') },
        right: { ref: { kind: 'text', text, name: p.file.path }, title: tr('Memory content', '内存内容') },
      }],
    });
  return (
    <>
      {conflict && (
        <Banner
          type="warning"
          actions={[
            { text: tr('Load File System Changes', '载入磁盘上的更改'), run: doc.takeDisk },
            { text: tr('Keep Memory Changes', '保留我的编辑'), run: () => void doc.keepMemory() },
            { text: tr('Show Difference', '显示差异'), run: showDifference },
          ]}
        >
          {tr(`Changes have been made to “${fileName(p.file.path)}” in memory and on disk.`, `“${fileName(p.file.path)}” 在内存和磁盘上都有更改。`)}
        </Banner>
      )}
      {disk.lossy && <Banner type="warning">{lossyText(disk.encoding)}</Banner>}
      <ListConflictBanner file={p.file} text={text} />
      <Content {...p} payload={disk} text={text} readOnly={!!p.external || !isEditable(disk)} onChange={doc.edit} onBlur={() => void doc.save()} status={status} />
    </>
  );
}

function RevisionFile(p: FileTabProps & { rev: string }) {
  const [state, setState] = useState<{ payload?: ContentPayload; error?: { code: string; message: string } }>({});
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let live = true;
    rpc('content.load', { ref: { kind: 'revision', ...p.file, rev: p.rev } }).then(
      (payload) => live && setState({ payload }),
      (e) => live && setState({ error: toRpcError(e) }),
    );
    return () => {
      live = false;
    };
  }, [p.id, attempt]);
  if (state.error) return <LoadError error={state.error} retry={() => (setState({}), setAttempt(attempt + 1))} />;
  return state.payload ? <Content {...p} payload={state.payload} text={state.payload.text} readOnly /> : <Loading />;
}

const Loading = () => (
  <div className="hist-center">
    <Spinner />
  </div>
);
const LoadError = ({ error, retry }: { error: { message: string }; retry: () => void }) => (
  <EmptyState lines={[tr('Cannot load the file', '无法载入文件'), error.message, [{ link: tr('Refresh', '刷新'), onClick: retry }]]} />
);

const EOL: Record<EolKind, 'LF' | 'CRLF' | 'CR' | 'Mixed' | undefined> = { lf: 'LF', crlf: 'CRLF', cr: 'CR', mixed: 'Mixed', none: undefined };
const lossyText = (encoding: string) => tr(`The file contains bytes that are not valid ${encoding} and is opened read-only to avoid damaging them.`, `文件含有不属于 ${encoding} 编码的字节，为避免损坏内容已以只读方式打开。`);
const sizeText = (n: number) => (n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`);

/** 不能作为文本编辑的内容给出说明或预览；null 表示普通文本。 */
function placeholder(p: ContentPayload, file: FileId, rev?: string): ReactNode {
  const external = rev || without('desktop') ? [] : [[{ link: tr('Open in external editor', '在外部编辑器中打开'), onClick: () => services.openExternal(file) }]];
  if (!p.exists) return <EmptyState lines={[rev ? tr('The file does not exist in this revision', '此修订中没有该文件') : tr('The file does not exist', '文件不存在')]} />;
  if (p.submoduleCommit) return <EmptyState lines={[tr('Submodule', '子模块'), p.submoduleCommit]} />;
  if (p.imageDataUrl) return <ImagePreview url={p.imageDataUrl} name={fileName(file.path)} size={p.size} />;
  if (p.tooLarge) return <EmptyState lines={[tr(`The file is too large to be shown: ${sizeText(p.size)}`, `文件过大，无法显示：${sizeText(p.size)}`), ...external]} />;
  if (p.binary) return <EmptyState lines={[tr(`Binary file, ${sizeText(p.size)}`, `二进制文件，${sizeText(p.size)}`), ...external]} />;
  return null;
}

function ImagePreview({ url, name, size }: { url: string; name: string; size: number }) {
  const [dim, setDim] = useState<{ w: number; h: number } | null>(null);
  return (
    <div className="hist-image">
      <div className="hist-image-info secondary">{[dim && `${dim.w}×${dim.h}`, sizeText(size)].filter(Boolean).join('  ')}</div>
      <div className="hist-image-area">
        <img src={url} alt={name} draggable={false} onLoad={(e) => setDim({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })} />
      </div>
    </div>
  );
}

interface ContentProps extends FileTabProps {
  payload: ContentPayload;
  text: string;
  readOnly: boolean;
  onChange?: (text: string) => void;
  onBlur?: () => void;
  status?: LineStatusOptions;
}

function Content({ id, file, rev, go, focus, annotate, payload, text, readOnly, onChange, onBlur, status }: ContentProps) {
  const [handle, setHandle] = useState<CodeEditorHandle | null>(null);
  const [annotated, setAnnotated] = useState(!!annotate);
  const [caret, setCaret] = useState({ line: 1, column: 1 });
  const [softWrap, setSoftWrap] = useUiState('fileEditor.softWrap', false);
  const showWhitespace = useSettings((s) => s.diff.showWhitespaces);
  const special = placeholder(payload, file, rev);
  const preview = previewFor(file.path);

  useEffect(() => {
    if (annotate) setAnnotated(true);
  }, [annotate]);
  // 光标马上放好：编辑器一出来就能打字，等到下一帧的话，手快或电脑忙时，字会落在文件开头。
  useLayoutEffect(() => {
    if (go) handle?.setCursor(go.line, go.column);
  }, [handle, go?.request]);
  useEffect(() => {
    if (!handle || !go) return;
    // 刚创建的编辑器尚未测量，下一帧再滚动才能居中。
    const f = requestAnimationFrame(() => {
      handle.scrollToLine(go.line, { align: 'center', column: go.column, moveCursor: false });
      handle.focus();
    });
    return () => cancelAnimationFrame(f);
  }, [handle, go?.request]);
  useFocusOnActivate(() => {
    handle?.focus();
    // 被忽略的文件改了没有通知，切到这个标签时重新读一次。
    if (!rev) void openDocument(file).load();
  });
  useEffect(() => void (focus !== undefined && handle?.focus()), [focus]);
  const moveLines = () => {
    if (!handle || !status || readOnly || rev) return null;
    const { state } = handle.view;
    const list = state.field(lineStatusField, false) ?? [];
    const picked = statusesInSelection(state).map((i) => list[i]).filter((t) => (t.range.data as StatusData | undefined)?.listId);
    if (!picked.length) return null;
    const work = picked.map((t) => currentWork(state.doc, t));
    // 选区内的块连成一个区间一起移动。
    const span = { work: [work[0][0], work[work.length - 1][1]], base: [picked[0].range.base[0], picked[picked.length - 1].range.base[1]] } as LineStatusRange;
    return () => void moveLinesDialog(openDocument(file), span);
  };
  const latestMove = useRef(moveLines);
  latestMove.current = moveLines;
  useEffect(() => {
    openFiles.set(id, { handle, annotated, setAnnotated, moveLines: () => latestMove.current() });
    return () => void openFiles.delete(id);
  }, [id, handle, annotated]);

  const annotations = useAnnotations(annotated && !special, file, rev, () => setAnnotated(false));
  const added = useFileGutters({ file, rev, text, handle });
  const gutters = useMemo(() => [...(annotations ? [annotations] : []), ...added], [annotations, added]);
  const extra = useFileExtensions({ file, rev, text, handle });
  const extensions = useMemo(
    () => [
      EditorView.updateListener.of((u) => {
        if (!u.docChanged && !u.selectionSet) return;
        const head = u.state.selection.main.head;
        const l = u.state.doc.lineAt(head);
        setCaret({ line: l.number, column: head - l.from + 1 });
      }),
      ...extra,
    ],
    [extra],
  );
  useEditorStatus(id, {
    path: displayPath(file),
    ...(special ? null : { ...caret, eol: EOL[payload.eol], encoding: payload.bom ? `${payload.encoding} (BOM)` : payload.encoding }),
    readOnly,
  });
  if (special) return special;

  const target = (): FileTarget => ({ files: [file], directory: false, rev, lines: selectedLines(handle) });
  const rollbackEntry = (): MenuEntry => {
    const changed = handle && status && !readOnly ? statusesInSelection(handle.view.state) : [];
    return changed.length > 0 && { text: tr('Rollback Lines', '回滚行'), icon: 'rollback', shortcut: formatShortcut(isMac ? 'Mod+Alt+Z' : 'Ctrl+Alt+Z'), run: () => rollbackStatuses(handle!.view, changed, status!.baseText) };
  };
  const elsewhere = (): MenuEntry => !rev && !without('desktop') && { text: tr('Open in External Editor', '在外部编辑器中打开'), run: () => services.openExternal(file, (handle?.cursorLine() ?? 0) + 1) };
  // 单文件窗口没有项目，与 Git、运行有关的都用不上。
  const bodyMenu = (): MenuEntry[] => useLoose.getState().on ? [...editEntries(), '-', elsewhere()] : [...editEntries(), '-', ...(rev ? [] : fileMenuParts([file], 'editor', handle?.cursorLine())), rollbackEntry(), '-', gitSubmenu(target()), '-', !!rev && { text: tr('Open Current Version', '打开当前版本'), icon: 'edit', run: () => openFile({ ref: { kind: 'worktree', ...file }, line: handle?.cursorLine() }) }, elsewhere()];
  const gutterMenu = (e: ReactMouseEvent) => {
    // 正文与注解列各有自己的菜单，这里只处理其余装订线区域。
    if (e.defaultPrevented || !(e.target as Element).closest('.cm-gutters')) return;
    const view = handle!.view;
    const line = view.state.doc.lineAt(view.lineBlockAtHeight(e.clientY - view.documentTop).from).number - 1;
    const inSelection = handle!.selectedLines().some(([a, b]) => a <= line && line < b);
    if (!inSelection) handle!.setCursor(line);
    openContextMenu(e, () => [
      fileCommand('file.annotate', target()),
      '-',
      rollbackEntry(),
      'file.moveLines',
      fileCommand('file.showHistoryForSelection', target()),
      '-',
      { text: tr('Soft-Wrap', '自动换行'), checked: softWrap, run: () => setSoftWrap(!softWrap) },
    ]);
  };

  const editor = (
    <CodeEditor
      value={text}
      docKey={id}
      fileName={file.path}
      readOnly={readOnly}
      readOnlyNotice={rev ? { text: tr('File is read-only', '文件为只读'), action: tr('Open Current Version', '打开当前版本'), onAction: () => openFile({ ref: { kind: 'worktree', ...file } }) } : undefined}
      onChange={onChange}
      gutters={gutters}
      lineStatus={rev ? undefined : status}
      softWrap={softWrap}
      showWhitespace={showWhitespace}
      extensions={extensions}
      ariaLabel={rev ? `${file.path} (${shortHash(rev)})` : file.path}
      autoFocus={focus !== undefined}
      onReady={setHandle}
      onContextMenu={(e) => {
        e.preventDefault();
        openMenuAt(pointRect(e), bodyMenu);
      }}
    />
  );
  return (
    <div className="hist-file" data-context="fileEditor" onContextMenu={gutterMenu} onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && onBlur?.()}>
      {preview ? <WithPreview def={preview} ctx={{ file, rev, text, handle }} editor={editor} /> : editor}
    </div>
  );
}

/** 注解列；载入完成前返回 null，不占位置。 */
function useAnnotations(on: boolean, file: FileId, rev: string | undefined, onClose: () => void) {
  const [state, setState] = useState<{ source: AnnotateGutter; gutter: AnnotateGutter['gutter'] } | null>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    if (!on) return;
    const source = createAnnotateGutter({ ...file, rev, onChange: () => setState({ source, gutter: source.gutter }), onClose: () => close.current() });
    return () => {
      source.dispose();
      setState(null);
    };
  }, [on, file.root, file.path, rev]);
  return state?.gutter ?? null;
}

/** 编辑、对照、预览三种显示方式；编辑器始终挂载，切换时撤销历史与光标都还在。 */
function WithPreview({ def, ctx, editor }: { def: FilePreview; ctx: FileContext; editor: ReactNode }) {
  const [mode, setMode] = useUiState<'editor' | 'split' | 'preview'>(`fileEditor.view.${def.id}`, 'split');
  const View = def.component;
  const button = (m: typeof mode, icon: string, text: string) => <IconButton size="inline" icon={icon} text={text} checked={mode === m} onClick={() => setMode(m)} />;
  return (
    <div className="fpv" data-view={mode}>
      <Splitter direction="horizontal" storageKey={`fileEditor.split.${def.id}`} defaultSize={0.5} minFirst={160} minSecond={160} collapsed={mode === 'editor' ? 'second' : mode === 'preview' ? 'first' : null} first={editor} second={mode === 'editor' ? null : <View {...ctx} />} />
      <div className="fpv-modes">
        {button('editor', 'edit', tr('Editor Only', '只看编辑器'))}
        {button('split', 'splitVertically', tr('Editor and Preview', '编辑器与预览'))}
        {button('preview', 'previewDiffRight', tr('Preview Only', '只看预览'))}
      </div>
    </div>
  );
}
