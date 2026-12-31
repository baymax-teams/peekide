import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { knownErrors, translateError } from './errorText';

const CORE = join(__dirname, '../../crates/core/src');
const files = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(join(dir, e.name)) : e.name.endsWith('.rs') ? [join(dir, e.name)] : []));
/** 由程序自身的错误引起、只给 AI 客户端看的，或界面按错误码另有说明的。 */
const INTERNAL = /^(Bad |Nothing to choose for|Unknown (side|control|tool|shell|command|project|root|repository|session|changelist|round|comment|log view|run configuration)|Invalid (commit hash|config|core\.|directory name|expected hash|gpgSign|index stage|shelf id)|Not a(n)? (content hash|applicable|part|absolute|repository of|untrusted|stash)|Unsupported (merge|pull|source)|Unexpected|Refusing|Path |Worktree path|Base path|The (base|directory) path|Parent directory|The file is outside the project|No (such file:|parent directory|previous position|file to preview|comment|method|open project|project is open|run configuration|valueOf)|Several projects|Options |Incompatible merge|Only available|Patch index|Repository is not open|JDWP|The debugged program sent|The expression calls|Empty (path|query)|Name is required|commitMessage|file is missing|id or config|unknown helper|View version|Log view|Content not found|It has not been|File to be changed|Verification failed|java\.lang)/;
/** 错误码在 errorMessage.ts 或使用处另有更完整的说明。 */
const CODES = new Set(['wouldOverwrite', 'queueDamaged', 'recordNotCleared', 'dataUnreadable', 'pathOccupied', 'noHandshake', 'noConnection', 'invokeTimeout', 'noCode', 'jdwp', 'threw', 'internal', 'noRecycleBin']);

const messages = () => {
  const out = new Set<string>();
  for (const f of files(CORE)) {
    const text = readFileSync(f, 'utf8').split('#[cfg(test)]')[0];
    for (const m of text.matchAll(/RpcError::(?:new\(\s*"(\w+)",\s*|invalid\(|not_found\()(?:format!\()?"((?:[^"\\]|\\.)*)"/g)) {
      if (m[1] && CODES.has(m[1])) continue;
      out.add(m[2].replace(/\{[^{}]*\}/g, '{}').replace(/\\n/g, '\n').replace(/\\"/g, '"'));
    }
  }
  return [...out];
};

describe('backend messages', () => {
  it('have a Chinese version', () => {
    const known = new Set(knownErrors);
    // 只有占位符的由调用处拼成，没有可翻译的部分。
    const missing = messages().filter((m) => !known.has(m) && !INTERNAL.test(m) && /[a-z]{3}/.test(m.replace(/\{\}/g, '')));
    expect(missing).toEqual([]);
  });
  it('no longer produced are removed', () => {
    const used = new Set(messages());
    const all = files(CORE).map((f) => readFileSync(f, 'utf8')).join('\n');
    // 有些不是直接写在构造错误的地方。
    const appears = (m: string) => used.has(m) || m.split('{}').every((part) => all.includes(part));
    expect(knownErrors.filter((m) => !appears(m))).toEqual([]);
  });
  it('are filled in', () => {
    expect(translateError("The branch 'a b' is not fully merged to 'main'")).toBe('分支“a b”还没有完全合并到“main”');
    expect(translateError('File already exists: x/y')).toBe('文件已经存在：x/y');
    expect(translateError('something else')).toBeNull();
  });
});
