/** 浏览器不让页面自己读剪贴板时（不是 https 的地址），请用户在这里按一次粘贴键。 */
import { useState } from 'react';
import { tr } from '@/i18n';
import { isMac } from '@/platform';
import { openDialog } from '@/state/dialogs';
import { Dialog, TextArea } from '@/ui';
import { canReadClipboard, readClipboard } from './editing';

function PasteDialog({ close }: { close: (text?: string) => void }) {
  const [text, setText] = useState('');
  const key = isMac ? '⌘V' : 'Ctrl+V';
  return (
    <Dialog title={tr('Paste from Clipboard', '粘贴剪贴板内容')} width={420} okText={tr('Continue', '继续')} okDisabled={!text} onOk={() => close(text)}>
      <div
        onPaste={(e) => {
          e.preventDefault();
          close(e.clipboardData.getData('text/plain'));
        }}
      >
        <TextArea
          value={text} onChange={setText} rows={4} mono autoFocus style={{ width: '100%' }} aria-label={tr('Paste here', '在这里粘贴')}
          placeholder={tr(`The browser does not let this page read the clipboard. Press ${key} here`, `浏览器不让这个页面自己读剪贴板。请在这里按 ${key}`)}
        />
      </div>
    </Dialog>
  );
}

/** 剪贴板里的文字；用户没有粘贴就关掉时为 undefined。 */
export const clipboardText = (): Promise<string | undefined> => (canReadClipboard() ? readClipboard() : openDialog(PasteDialog, {}));
