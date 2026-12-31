/** 设置页“语言”：用不着的关掉，改动立即生效。 */
import { useState } from 'react';
import { rpc } from '@/api/client';
import { tr } from '@/i18n';
import { languages, useLanguagesOff } from '@/state/languages';
import type { Language } from '@/state/languages';
import { notifyError } from '@/state/notifications';
import { Checkbox } from '@/ui';

export function LanguagesPage() {
  const off = useLanguagesOff().split(',');
  const [busy, setBusy] = useState<string | null>(null);
  const turn = async (l: Language, on: boolean) => {
    setBusy(l.id);
    try {
      await rpc('lang.turn', { language: l.id, on });
    } catch (e) {
      notifyError(l.title, e);
    }
    setBusy(null);
  };
  return (
    <div className="lang">
      <p className="set-comment">
        {tr(
          'Turn off the languages you do not use. Their SDKs are no longer looked for, and they no longer appear among run configurations, suggestions and the buttons next to line numbers. Editing, highlighting and search work as before. Saved configurations and breakpoints are kept.',
          '用不着的语言可以关掉：不再查找它的 SDK，运行配置、建议和行号旁的按钮里也不再出现。编辑、高亮和搜索照常，已保存的配置和断点都留着。',
        )}
      </p>
      {languages().map((l) => (
        <div key={l.id} className="lang-row">
          <Checkbox checked={!off.includes(l.id)} disabled={busy === l.id} onChange={(on) => void turn(l, on)} comment={l.about || undefined}>{l.title}</Checkbox>
        </div>
      ))}
    </div>
  );
}
