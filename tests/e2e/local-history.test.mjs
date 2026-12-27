// 本地历史：编辑、外部修改与删除都能找回。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { isolatedGitEnv } from './fixture.mjs';
import { action, button, dialog, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

test('保存、外部修改后逐个比较并恢复；目录里删除的文件也能找回', () => {
  const dir = temp('本地 历史');
  const git = (...a) => execFileSync('git', a, { cwd: dir, env: isolatedGitEnv(env().demo) });
  const at = (p) => path.join(dir, p);
  fs.mkdirSync(at('src'));
  fs.writeFileSync(at('src/a.txt'), 'one\n');
  fs.writeFileSync(at('src/b.txt'), 'bee\n');
  git('init', '-q');
  git('add', '-A');
  git('commit', '-qm', 'x');
  return open(async (page) => {
    await action(page, 'toolWindow.files');
    const root = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path);
    await page.evaluate(async (root) => (await import('/src/features/search/nav.ts')).jump({ root, path: 'src/a.txt' }), root);
    await page.locator('[data-editor-active] .cm-content').click();
    await page.keyboard.press(process.platform === 'darwin' ? 'Meta+Home' : 'Control+Home');
    await page.keyboard.press('End');
    await page.keyboard.type(' two');
    await page.keyboard.press(process.platform === 'darwin' ? 'Meta+s' : 'Control+s');
    await until(() => fs.readFileSync(at('src/a.txt'), 'utf8') === 'one two\n', 'saved', 20000);
    fs.writeFileSync(at('src/a.txt'), 'outside\n');
    await until(async () => (await env().rpc('local.list', { project: (await env().rpc('project.open', { path: dir })).id, file: { root, path: 'src/a.txt' } })).length === 3, 'recorded', 20000);

    await page.locator('[data-editor-active] .cm-content').click();
    await action(page, 'file.localHistory');
    const tab = page.locator('[data-editor-active]');
    await tab.getByText('Today', { exact: true }).waitFor();
    assert.equal(await tab.getByRole('treeitem').count(), 4);
    await tab.getByRole('treeitem').filter({ hasText: 'Edited' }).click();
    await tab.locator('.local-diff').getByText('one two').first().waitFor();
    await tab.locator('.local-diff').getByText('outside').first().waitFor();
    await shot(page, 'local-history');
    await tab.getByRole('button', { name: 'Restore This Version' }).click();
    await button(page, 'Restore').click();
    await until(() => fs.readFileSync(at('src/a.txt'), 'utf8') === 'one two\n', 'restored');

    // 删掉整个目录，再从目录的历史里找回其中一个。
    const project = (await env().rpc('project.open', { path: dir })).id;
    await env().rpc('files.trash', { project, files: [{ root, path: 'src' }] });
    await page.evaluate(async (root) => (await import('/src/features/local/LocalHistory.tsx')).openLocalHistory({ root, path: '' }, true), root);
    await tab.getByRole('treeitem').filter({ hasText: 'b.txt' }).filter({ hasText: 'Deleted' }).click();
    await tab.locator('.local-diff').getByText('bee').first().waitFor();
    await tab.getByRole('button', { name: 'Restore This Version' }).click();
    await until(() => fs.existsSync(at('src/b.txt')) && fs.readFileSync(at('src/b.txt'), 'utf8') === 'bee\n', 'file is back');
    assert.equal(await dialog(page).count(), 0);
  }, { project: dir });
});
