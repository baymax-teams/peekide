// 同一个文件接连被改（AI 照着意见再改一遍）：开着的列表要跟上，不用关掉重开。
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { isolatedGitEnv } from './fixture.mjs';
import { action, env, open, setup, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

function project(name) {
  const dir = temp(name);
  const git = (...a) => execFileSync('git', a, { cwd: dir, env: isolatedGitEnv(env().demo) });
  fs.writeFileSync(path.join(dir, 'a.js'), 'one\n');
  git('init', '-q');
  git('add', '-A');
  git('commit', '-qm', 'x');
  return { dir, git, write: (text) => fs.writeFileSync(path.join(dir, 'a.js'), text) };
}

test('AI 审查：已经在列表里的文件再改一次，行数跟着变；提交之后也重读', () => {
  const { dir, git, write } = project('review again');
  return open(async (page) => {
    await action(page, 'review.start');
    await page.getByText('Nothing has changed since this round started').waitFor();
    const plus = (n) => page.locator('.review-plus').getByText(`+${n}`, { exact: true }).waitFor({ timeout: 10000 });
    write('one\ntwo\n');
    await plus(1);
    await page.waitForTimeout(1500);
    write('one\ntwo\nthree\n');
    await plus(2);
    await page.waitForTimeout(1500);
    git('commit', '-qam', 'y');
    write('one\ntwo\nthree\nfour\n');
    await plus(3);
  }, { project: dir });
});

test('本地历史：开着的标签里，同一个文件在外面再改一次也会多出一条', () => {
  const { dir, write } = project('history again');
  return open(async (page) => {
    const root = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path);
    await page.evaluate(async (root) => (await import('/src/features/search/nav.ts')).jump({ root, path: 'a.js' }), root);
    await page.locator('[data-editor-active] .cm-content').click();
    write('two\n');
    await page.locator('[data-editor-active] .cm-content').getByText('two').waitFor();
    await action(page, 'file.localHistory');
    const rows = page.locator('[data-editor-active]').getByRole('treeitem');
    await rows.nth(1).waitFor();
    await page.waitForTimeout(1500);
    const before = await rows.count();
    write('three\n');
    await until(async () => (await rows.count()) > before, 'a new version', 10000);
  }, { project: dir });
});
