// 页面由别的程序提供时：它要求打开文件，以及把意见发到它的对话里。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { button, dialog, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';
import { execFileSync } from 'node:child_process';
import { isolatedGitEnv } from './fixture.mjs';

before(setup);
after(teardown);

const make = (name) => {
  const dir = temp(name);
  fs.mkdirSync(path.join(dir, 'src'));
  for (const f of ['a.txt', 'src/b.txt']) fs.writeFileSync(path.join(dir, f), Array.from({ length: 80 }, (_, i) => `${f} line ${i + 1}`).join('\n'));
  for (const a of [['init', '-q', '-b', 'main'], ['add', '.'], ['-c', 'user.name=t', '-c', 'user.email=t@example.com', 'commit', '-qm', 'first']]) execFileSync('git', a, { cwd: dir, env: isolatedGitEnv(env().demo) });
  return dir;
};
/** 那个程序的替身：在页面自己的脚本之前放好接口。 */
const host = (page, waiting = []) => page.addInitScript((waiting) => {
  const h = (window.host = { waiting, open: null, sent: [], shown: [], kept: [], fail: '' });
  window.peekideHost = {
    onOpen: (open) => { h.open = open; for (const f of h.waiting.splice(0)) open(f); },
    keep: (call) => void h.kept.push(call),
    chats: {
      list: async (project) => ((h.project = project), [{ id: '1', title: '当前的对话', current: true }, { id: '2', title: '忙着的对话', busy: true }]),
      send: async (project, text, id) => { if (h.fail) throw new Error(h.fail); h.sent.push({ project, text, id }); return { id: id ?? 'new', title: id ? '当前的对话' : '新对话' }; },
      show: (id) => h.shown.push(id),
    },
  };
}, waiting);
const tab = (page) => page.locator('[data-editor-area] [role=tab][aria-selected=true]').innerText().then((t) => t.trim());
const project = (page) => page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project?.path);
const hosted = { skip: !process.env.PEEKIDE_HOSTED && '页面不是由别的程序提供的' };

test('打开文件：启动前攒下的、当前项目里的、别的项目里的；没保存时先问', hosted, () => {
  const [one, two] = [make('来源 一'), make('来源 二')];
  return open(async (page) => {
    await host(page, [{ project: one, path: path.join(one, 'src/b.txt'), line: 60 }]);
    await page.reload();
    await until(async () => (await tab(page).catch(() => '')) === 'b.txt', 'the waiting file', 20000);
    await page.locator('.statusbar').getByText('60:1').waitFor();
    assert.equal(await project(page), one);
    const go = (f) => page.evaluate((f) => window.host.open(f), f);
    await go({ project: one, path: path.join(one, 'a.txt') });
    await until(async () => (await tab(page)) === 'a.txt', 'a file of this project');
    // 同一个文件再来一次：换到新的行，不另开标签。
    await go({ project: one, path: path.join(one, 'src/b.txt'), line: 5 });
    await page.locator('.statusbar').getByText('5:1').waitFor();
    assert.equal(await page.locator('[data-editor-area] [role=tab]').count(), 2);
    await page.locator('[data-editor-active] .cm-content').click();
    await page.keyboard.type('X');
    await go({ project: two, path: path.join(two, 'a.txt'), line: 3 });
    // 自动保存或询问之后才离开；文件里不能丢字。
    await until(async () => (await project(page)) === two || (await dialog(page).count()) > 0, 'left or asked', 20000);
    if (await dialog(page).count()) await dialog(page).getByRole('button', { name: /^Save/ }).first().click();
    await until(async () => (await project(page)) === two && (await tab(page).catch(() => '')) === 'a.txt', 'the other project', 20000);
    await page.locator('.statusbar').getByText('3:1').waitFor();
    assert.match(fs.readFileSync(path.join(one, 'src/b.txt'), 'utf8'), /X/);
    // 连着来几个，按次序打开，停在最后一个上。
    await page.evaluate((l) => l.forEach((f) => window.host.open(f)), [{ project: one, path: path.join(one, 'a.txt') }, { project: two, path: path.join(two, 'src/b.txt'), line: 9 }]);
    await until(async () => (await project(page)) === two && (await tab(page).catch(() => '')) === 'b.txt', 'the last of several', 20000);
    await page.locator('.statusbar').getByText('9:1').waitFor();
  });
});

test('只要求打开项目；选目录时请用户多授权一个，直接进到那里', hosted, () => {
  const [one, two] = [make('授权 一'), make('授权 二')];
  return open(async (page) => {
    await host(page, [{ project: one }]);
    await page.reload();
    await until(async () => (await project(page).catch(() => '')) === one, 'the waiting project', 20000);
    await page.evaluate((f) => window.host.open(f), { project: two });
    await until(async () => (await project(page)) === two, 'the next project', 20000);
    const pick = () => page.evaluate(async () => void (await import('/src/app/pickers.ts')).pickDirectory({ title: 'Pick One' }));
    // 那个程序没有这个本事时没有按钮。
    await pick();
    await dialog(page).getByText('Pick One').waitFor();
    assert.equal(await button(page, 'Authorize a Folder…').count(), 0);
    await button(page, 'Cancel').click();
    await page.evaluate((dir) => Object.assign(window.peekideHost, { grant: async () => [dir], places: 'Shared folders' }), two);
    await pick();
    await button(page, 'Authorize a Folder…').click();
    await dialog(page).getByText('src', { exact: true }).waitFor();
    assert.equal(await dialog(page).getByLabel('Folder', { exact: true }).getAttribute('placeholder'), 'Shared folders');
    await shot(page, 'hosted-grant');
  });
});

test('页面消失时还没存的编辑交出去；放弃的、存过的不交', hosted, () => {
  const dir = make('没存的');
  return open(async (page) => {
    await host(page, [{ project: dir, path: path.join(dir, 'a.txt') }]);
    await page.reload();
    await until(async () => (await tab(page).catch(() => '')) === 'a.txt', 'file', 20000);
    const kept = () => page.evaluate(() => (window.dispatchEvent(new PageTransitionEvent('pagehide')), window.host.kept.splice(0).map((c) => [c.cmd, c.args.file?.path, c.args.text?.split('\n')[0]])));
    assert.deepEqual(await kept(), []);
    // 上面那一次之后页面以为自己要走了，重新载入才算数。
    const again = async () => { await host(page, [{ project: dir, path: path.join(dir, 'a.txt') }]); await page.reload(); await until(async () => (await tab(page).catch(() => '')) === 'a.txt', 'file', 20000); await page.locator('[data-editor-active] .cm-line').first().click(); await page.keyboard.press('Home'); };
    await again();
    await page.keyboard.type('new ');
    assert.deepEqual(await kept(), [['content.save', 'a.txt', 'new a.txt line 1']]);
    await again();
    await page.keyboard.type('saved ');
    await page.keyboard.press('Control+s');
    await until(() => fs.readFileSync(path.join(dir, 'a.txt'), 'utf8').startsWith('saved '), 'saved');
    await page.waitForTimeout(300);
    assert.deepEqual(await kept(), []);
  });
});

test('把意见发到对话：选已有的、新开一个、失败时说明', hosted, () => {
  const dir = make('意见');
  return open(async (page) => {
    await host(page);
    await page.reload();
    await until(async () => (await project(page).catch(() => '')) === dir, 'project', 20000);
    const p = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.id);
    const add = (file, line, code, text) => env().rpc('review.comment', { project: p, file: { root: dir, path: file }, line, code, text });
    await env().rpc('review.start', { project: p });
    await add('src/b.txt', 4, 'src/b.txt line 5', '这里 [要] 改名\n第二行');
    const second = await add('a.txt', 0, 'a.txt line 1', 'done already');
    await env().rpc('review.comment', { project: p, id: second, resolved: true });
    await page.evaluate(async () => (await import('/src/features/review/store.ts')).showReview());
    const send = page.getByRole('button', { name: 'Send to a Conversation' });
    await send.click();
    const menu = page.getByRole('menu');
    await menu.getByRole('menuitem', { name: /忙着的对话/ }).getByText('working, will queue').waitFor();
    await shot(page, 'hosted-send');
    await menu.getByRole('menuitem', { name: /当前的对话/ }).click();
    const sent = () => page.evaluate(() => window.host.sent);
    await until(async () => (await sent()).length === 1, 'sent');
    assert.deepEqual(await sent(), [{ project: dir, id: '1', text: `Please address these review comments:\n\n${path.join(dir, 'src/b.txt')}:5\n    src/b.txt line 5\n这里 [要] 改名\n第二行` }]);
    const note = page.locator('.noti-balloon', { hasText: 'Sent 1 comment to' }).last();
    await note.getByText('Show the Conversation').click();
    assert.deepEqual(await page.evaluate(() => window.host.shown), ['1']);
    await send.click();
    await menu.getByRole('menuitem', { name: 'New Conversation' }).click();
    await until(async () => (await sent()).length === 2, 'sent to a new one');
    assert.equal((await sent())[1].id, undefined);
    await page.evaluate(() => (window.host.fail = 'no model'));
    await send.click();
    await menu.getByRole('menuitem', { name: /当前的对话/ }).click();
    await page.getByText('no model').first().waitFor();
    // 没发出去的仍是未处理；发出去之后由用户决定是否标记。
    assert.equal((await env().rpc('review.get', { project: p })).comments.filter((c) => !c.resolved).length, 1);
    await page.evaluate(() => (window.host.fail = ''));
    await send.click();
    await menu.getByRole('menuitem', { name: /当前的对话/ }).click();
    await page.getByText('Mark as Handled').last().click();
    await until(async () => (await env().rpc('review.get', { project: p })).comments.every((c) => c.resolved), 'handled');
    await until(() => send.isDisabled(), 'nothing left to send');
  }, { project: dir });
});
