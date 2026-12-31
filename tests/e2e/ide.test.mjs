// 从其他 IDE 导入项目；在同一个窗口里换项目；主菜单的显示方式；设置的分组。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { remove } from './env.mjs';
import { action, button, dialog, env, open, settings, setup, shop, shot, teardown, temp, until } from './shell-lib.mjs';

before(setup);
after(teardown);

const put = (dir, files) => {
  for (const [p, t] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), t);
  }
  return dir;
};
const slash = (p) => p.replaceAll('\\', '/');
const WORKSPACE = `<project version="4"><component name="RunManager" selected="Node.js.后端">
  <configuration name="前端" type="js.build_tools.npm"><package-json value="$PROJECT_DIR$/package.json" /><command value="run" /><scripts><script value="dev" /></scripts></configuration>
  <configuration name="后端" type="NodeJSConfigurationType" path-to-js-file="$PROJECT_DIR$/server.js" />
  <configuration name="随手" type="NodeJSConfigurationType" path-to-js-file="$PROJECT_DIR$/x.js" temporary="true" />
  <configuration name="远程" type="Remote" /></component></project>`;
const sample = (name) => put(temp(name), { 'package.json': '{"scripts":{"dev":"node server.js"}}', 'server.js': 'console.log(1);\n', 'a.js': 'let a = 1;\nlet b = 2;\nlet c = 3;\n', '.idea/workspace.xml': WORKSPACE });
/** 造出别的 IDE 的“最近项目”。 */
function recents(list) {
  const entry = ([p, at]) => `<entry key="${slash(p)}"><value><RecentProjectMetaInfo><option name="activationTimestamp" value="${at}" /></RecentProjectMetaInfo></value></entry>`;
  const file = (l) => `<application><component name="RecentProjectsManager"><option name="additionalInfo"><map>${l.map(entry).join('')}</map></option></component></application>`;
  for (const [ide, l] of Object.entries(list)) put(env().dir, { [`ide/${ide}/options/recentProjects.xml`]: file(l) });
}
const names = (page) => page.locator('.ide-list .ide-row .ide-text > div:first-child').allInnerTexts();
const project = (page) => page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project?.name);
const tabs = (page) => page.locator('[data-editor-area] [role=tab]').allInnerTexts().then((l) => l.map((t) => t.trim()));
const openPath = (page, p) => page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), p);

test('从列表里挑一个项目打开，设置一起带过来', () => {
  const [web, tool] = [sample('网站 web'), put(temp('tool'), { 'main.go': 'package main\n' })];
  recents({ 'IntelliJIdea2026.1': [[web, 1798000000000], [path.join(env().dir, 'gone'), 5]], 'GoLand2025.3': [[tool, 1798100000000]] });
  return open(async (page) => {
    await page.getByRole('button', { name: 'Import from another IDE…' }).click();
    const box = dialog(page);
    await box.getByText('GoLand 2025.3').waitFor();
    assert.deepEqual(await names(page), [path.basename(tool), path.basename(web), 'gone']);
    assert.equal(await box.locator('.ide-row.missing').count(), 1);
    await shot(page, 'ide-projects');
    await box.getByPlaceholder('Search projects').fill('网站');
    await until(async () => (await names(page)).length === 1, 'filtered');
    await page.keyboard.press('Enter');
    await page.locator('.stripe').first().waitFor({ timeout: 20000 });
    await page.getByText('Settings Imported').first().waitFor();
    await page.getByText(/2 run configurations/).first().waitFor();
    await page.getByText(/1 configurations are of kinds not supported here: Remote/).first().waitFor();
    await shot(page, 'ide-imported');
    // 那边选中的那个，这里也选中。
    await until(async () => /后端/.test(await page.locator('[data-run-widget], .run-widget').first().innerText()), 'current configuration');
    const id = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.id);
    assert.deepEqual((await env().rpc('run.list', { project: id })).configs.map((c) => c.name).sort(), ['前端', '后端']);
  });
});

test('直接打开一个在别处配置过的项目：提示一次，之后不再提', () => {
  const dir = sample('提示');
  return open(async (page) => {
    await openPath(page, dir);
    await page.getByText('Set Up in Another IDE').first().waitFor({ timeout: 15000 });
    await page.getByText(/Found 2 run configurations/).first().waitFor();
    await shot(page, 'ide-offer');
    await openPath(page, shop());
    await until(async () => (await project(page)) === 'shop-app', 'left');
    await page.evaluate(async () => (await import('/src/state/notifications.ts')).removeNotification('ide.offer'));
    await openPath(page, dir);
    await until(async () => (await project(page)) === path.basename(dir), 'back');
    await page.waitForTimeout(1200);
    assert.equal(await page.getByText('Set Up in Another IDE').count(), 0);
  });
});

test('在同一个窗口里换项目：标签、光标、终端都还在；项目标签可选', () => {
  const [a, b] = [put(temp('甲 one'), { 'a.js': 'let a = 1;\nlet b = 2;\nlet c = 3;\n', 'b.js': '// b\n', 'gone.js': 'x\n' }), put(temp('乙 two'), { 'z.js': '// z\n' })];
  return open(async (page) => {
    await env().rpc('app.patchSettings', { patch: { appearance: { restoreTabs: true }, ui: { 'doNotAsk.openProject': 'tabs', 'terminal.shell': process.platform === 'win32' ? 'cmd' : 'sh' } } });
    await openPath(page, a);
    await page.locator('.stripe').first().waitFor({ timeout: 20000 });
    assert.equal(await page.locator('.ptabs').count(), 0, '只有一个项目时不占地方');
    const show = (f, line) => page.evaluate(async ([root, p, l]) => (await import('/src/services.ts')).services.openFile({ ref: { kind: 'worktree', root, path: p }, line: l }), [a, f, line]);
    await show('a.js', 2);
    await page.locator('.statusbar').getByText('3:1').waitFor();
    await show('gone.js');
    await show('b.js');
    await until(async () => (await tabs(page)).join() === 'a.js,gone.js,b.js', 'three files');
    await page.locator('[data-editor-area] [role=tab]').first().click();
    await page.keyboard.press('Alt+F12');
    const text = () => page.evaluate(() => [...document.querySelectorAll('.terms-pane:not([hidden]) .xterm-rows > div')].map((r) => r.textContent.replace(/\u00a0/g, ' ').trimEnd()).join('\n'));
    await until(async () => /[>$#]\s*$/m.test(await text()), 'prompt', 15000);
    await page.keyboard.type('echo still-here\n');
    await until(async () => (await text()).split('still-here').length > 2, 'echo', 15000);

    await openPath(page, b);
    await until(async () => (await project(page)) === path.basename(b), 'second project');
    assert.deepEqual(await tabs(page), []);
    fs.rmSync(path.join(a, 'gone.js'));
    const strip = page.locator('.ptabs');
    assert.deepEqual((await strip.getByRole('tab').allInnerTexts()).map((t) => t.trim().split('\n').pop()), [path.basename(a), path.basename(b)]);
    await page.evaluate(async () => (await import('/src/app/projects.ts')).reloadRecent());
    await strip.locator('.project-live').waitFor();
    await shot(page, 'project-tabs');

    // 换回来：中间不出现空白，开着的文件原样都在，删掉的那个也还开着（内容里会说明）。
    const blank = page.evaluate(() => new Promise((done) => {
      let seen = false;
      const m = new MutationObserver(() => (seen ||= !document.querySelector('.shell')));
      m.observe(document.body, { childList: true, subtree: true });
      setTimeout(() => (m.disconnect(), done(seen)), 1500);
    }));
    await strip.getByRole('tab').first().click();
    await until(async () => (await tabs(page)).join() === 'a.js,gone.js,b.js', 'files are back', 15000);
    assert.equal(await blank, false, '界面空过一下');
    await page.locator('[data-editor-area] [role=tab][aria-selected=true]').getByText('a.js').waitFor();
    await page.locator('.statusbar').getByText('3:1').waitFor();
    await until(async () => (await text()).includes('still-here'), 'the same terminal', 15000);
    assert.equal(await page.locator('.terms-bar [role=tab]').count(), 1);

    // 面板各开各的：第一个项目开着终端，第二个没有。
    const shown = () => page.locator('[data-tool-window]:visible').evaluateAll((l) => l.map((e) => e.dataset.toolWindow).sort().join());
    const first = await shown();
    assert.ok(first.includes('terminal'), first);
    await strip.getByRole('tab').nth(1).click();
    await until(async () => (await project(page)) === path.basename(b), 'second again');
    assert.ok(!(await shown()).includes('terminal'), await shown());
    await page.keyboard.press('Alt+F12');
    await until(async () => (await shown()).includes('terminal'), 'its own terminal');
    // 有程序在运行也直接换，不打扰。
    const id = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.id);
    fs.writeFileSync(path.join(b, 'wait.js'), 'setInterval(() => {}, 1000);\n');
    const item = await env().rpc('run.save', { project: id, shared: false, config: { id: '', name: 'wait', type: 'node', program: 'wait.js' } });
    await env().rpc('run.start', { project: id, id: item.id, options: {} });
    await strip.getByRole('tab').first().click();
    await until(async () => (await project(page)) === path.basename(a), 'first again');
    assert.equal(await dialog(page).count(), 0);
    assert.equal(await shown(), first);
    await until(async () => (await env().rpc('run.list', { project: id })).sessions.some((x) => x.phase !== 'exited'), 'still running');
    for (const x of (await env().rpc('run.list', { project: id })).sessions) await env().rpc('run.stop', { session: x.id, force: true });
    // 后台那个停在断点上了，标签上看得出来。
    assert.equal(await strip.locator('.project-live.stopped').count(), 0);
    await env().rpc('debug.setBreakpoint', { project: id, breakpoint: { file: { root: b, path: 'wait.js' }, line: 0, enabled: true } });
    await env().rpc('run.start', { project: id, id: item.id, options: { debug: true } });
    await strip.locator('.project-live.stopped').waitFor({ timeout: 20000 });
    for (const x of (await env().rpc('run.list', { project: id })).sessions) await env().rpc('run.stop', { session: x.id, force: true });

    // 在后台的这段时间里文件变了，换回来就要看到。
    await page.evaluate(async () => (await import('/src/state/layout.ts')).setToolWindowVisible('files', true));
    const entry = (name) => page.locator('[data-files-tree]').getByRole('treeitem', { name });
    fs.writeFileSync(path.join(a, '旧的.js'), '1');
    await entry('旧的.js').waitFor({ timeout: 15000 });
    await strip.getByRole('tab').nth(1).click();
    await until(async () => (await project(page)) === path.basename(b), 'second, to change files behind it');
    fs.writeFileSync(path.join(a, '后台新建.js'), '1');
    fs.rmSync(path.join(a, '旧的.js'));
    await page.waitForTimeout(1500);
    await strip.getByRole('tab').first().click();
    await entry('后台新建.js').waitFor({ timeout: 3000 });
    await entry('旧的.js').waitFor({ state: 'detached', timeout: 3000 });

    // 关掉不在眼前的那个；只剩一个就收起来。
    await strip.getByRole('tab').nth(1).hover();
    await strip.getByRole('tab').nth(1).getByRole('button', { name: 'Close' }).click();
    // 它也开着一个终端，先问一声。
    await dialog(page).getByText(/1 terminal\(s\) of this project are still open/).waitFor();
    await button(page, 'Close').click();
    await strip.waitFor({ state: 'detached' });
    assert.equal(await project(page), path.basename(a));
    // 标签条没了不等于一切正常：界面整个出错时它也不在。
    await page.locator('.titlebar [data-icon=settings_20]').waitFor();
    assert.ok(await page.locator('[data-editor-area]').isVisible());
    await env().rpc('app.patchSettings', { patch: { appearance: { restoreTabs: false }, ui: { 'doNotAsk.openProject': null, 'shell.projectTabs': null } } });
  });
});

test('关项目标签时有文件不肯关：留在原处，开着的文件都在；关窗时后台项目不肯走也一样', () => {
  const a = put(temp('甲 three'), { 'a.js': '// a\n', 'b.js': '// b\n' });
  const b = put(temp('乙 four'), { 'z.js': '// z\n' });
  return open(async (page) => {
    await env().rpc('app.patchSettings', { patch: { ui: { 'doNotAsk.openProject': 'tabs' } } });
    const show = (root, f) => page.evaluate(async ([root, p]) => (await import('/src/services.ts')).services.openFile({ ref: { kind: 'worktree', root, path: p } }), [root, f]);
    await openPath(page, b);
    await show(b, 'z.js');
    await until(async () => (await tabs(page)).join() === 'z.js', 'first project');
    // 后台的那个说“留下”。
    await page.evaluate(async () => {
      const { useLayout } = await import('/src/state/layout.ts');
      useLayout.setState((s) => ({ editors: s.editors.map((e) => ({ ...e, mayClose: async () => !window.stay })) }));
      window.stay = true;
    });
    await openPath(page, a);
    await show(a, 'a.js');
    await show(a, 'b.js');
    await until(async () => (await tabs(page)).join() === 'a.js,b.js', 'second project');
    // 换过去之前要关掉 b.js，用户说留下：项目和文件都不动。
    await page.evaluate(async () => {
      const { useLayout } = await import('/src/state/layout.ts');
      useLayout.setState((s) => ({ editors: s.editors.map((e) => ({ ...e, mayClose: async () => false })) }));
    });
    await page.locator('.ptabs').getByRole('tab').last().hover();
    await page.locator('.ptabs').getByRole('tab').last().getByRole('button', { name: 'Close' }).click();
    await page.waitForTimeout(500);
    assert.deepEqual([await project(page), await tabs(page)], [path.basename(a), ['a.js', 'b.js']]);
    await page.evaluate(async () => {
      const { useLayout } = await import('/src/state/layout.ts');
      useLayout.setState((s) => ({ editors: s.editors.map((e) => ({ ...e, mayClose: undefined })) }));
    });
    const close = () => page.evaluate(async () => {
      const { mayCloseParked, confirmLeave } = await import('/src/app/projects.ts');
      return (await mayCloseParked()) && (await confirmLeave('window'));
    });
    assert.equal(await close(), false);
    assert.deepEqual(await tabs(page), ['a.js', 'b.js']);
    await page.evaluate(() => (window.stay = false));
    assert.equal(await close(), true);
  });
});

test('关掉当前的标签：旁边那个的目录已经没了就换再旁边的，都没了就只关掉这个', () => {
  const [a, b, c] = ['甲 five', '乙 six', '丙 seven'].map((n) => put(temp(n), { 'a.js': '// a\n' }));
  return open(async (page) => {
    await env().rpc('app.patchSettings', { patch: { ui: { 'doNotAsk.openProject': 'tabs' } } });
    for (const p of [a, b, c, a]) {
      await openPath(page, p);
      await until(async () => (await project(page)) === path.basename(p), p);
    }
    const strip = page.locator('.ptabs').getByRole('tab');
    const shut = async () => {
      await strip.first().hover();
      await strip.first().getByRole('button', { name: 'Close' }).click();
    };
    assert.equal(await strip.count(), 3);
    remove(b);
    await shut();
    await until(async () => (await project(page)) === path.basename(c), 'the next one that can be opened');
    assert.equal(await strip.count(), 2);
    // 只剩一个打不开的：关掉就回到欢迎页。
    await strip.last().hover();
    await strip.last().getByRole('button', { name: 'Close' }).click();
    await page.locator('.welcome').waitFor();
    assert.equal(await project(page), undefined);
  }).finally(() => env().rpc('app.patchSettings', { patch: { ui: { 'doNotAsk.openProject': null, 'shell.projectTabs': null } } }));
});

const nav = (page) => dialog(page).getByRole('treeitem').allInnerTexts().then((l) => l.map((t) => t.trim()));
const pick = async (page, label, value) => {
  await dialog(page).getByLabel(label).click();
  await page.getByRole('option', { name: value, exact: true }).click();
};

test('主菜单：设置里换三种显示方式', () =>
  open(async (page) => {
    const bar = page.locator('.menubar');
    assert.equal(await bar.count(), 0);
    const set = async (value) => {
      await action(page, 'app.settings');
      await pick(page, 'Main menu:', value);
      await button(page, 'OK').click();
      await dialog(page).waitFor({ state: 'detached' });
    };
    await set('Merged with main toolbar');
    await bar.getByRole('menuitem', { name: 'File' }).waitFor();
    // 与项目控件在同一行，而且互不遮挡。
    const box = async (l) => (await l.boundingBox());
    let [m, w] = [await box(bar), await box(page.locator('[data-project-widget]'))];
    assert.ok(Math.abs(m.y + m.height / 2 - (w.y + w.height / 2)) < 6 && m.x + m.width <= w.x + 1, JSON.stringify([m, w]));
    await shot(page, 'menu-toolbar');
    await bar.getByRole('menuitem', { name: 'View' }).click();
    await page.getByRole('menuitem', { name: 'Tool Windows' }).waitFor();
    await page.keyboard.press('Escape');
    await set('Above main toolbar');
    await until(async () => { [m, w] = [await box(bar), await box(page.locator('[data-project-widget]'))]; return m && w && m.y + m.height <= w.y + 2; }, 'a line of its own');
    await shot(page, 'menu-above');
    assert.equal((await settings(page)).ui['shell.mainMenu'], 'separate');
    await set('Default (behind the menu button)');
    await bar.waitFor({ state: 'detached' });
  }, { project: shop(), platform: 'windows' }));

test('macOS 没有主菜单这一项，窗口里也没有菜单栏；左上角给窗口按钮留着空位', () =>
  open(async (page) => {
    // 在别的系统上设过，同步过来也不起作用。
    await env().rpc('app.patchSettings', { patch: { ui: { 'shell.mainMenu': 'separate' } } });
    await page.reload();
    await page.locator('[data-project-widget]').waitFor({ timeout: 20000 });
    assert.equal(await page.locator('.menubar, .titlebar-menu').count(), 0);
    const left = async () => (await page.locator('[data-project-widget]').boundingBox()).x;
    assert.ok((await left()) >= 74, `${await left()}`);
    // 全屏时窗口按钮收起，不必留；退出后要恢复。
    const full = (fullscreen) => page.evaluate(async (v) => (await import('/src/app/window.ts')).useWindowState.setState({ fullscreen: v }), fullscreen);
    await full(true);
    await until(async () => (await left()) < 40, 'full screen');
    await full(false);
    await until(async () => (await left()) >= 74, 'back');
    await action(page, 'app.settings');
    await dialog(page).getByText('Compact mode').waitFor();
    assert.equal(await dialog(page).getByText('Main menu:').count(), 0);
  }, { project: shop(), platform: 'macos' }));

test('设置的分组：外观只管外观，其余各归其位', () =>
  open(async (page) => {
    await action(page, 'app.settings');
    await dialog(page).getByText('Compact mode').waitFor();
    assert.deepEqual(await nav(page), ['Appearance & Behavior', 'Appearance', 'System', 'Keymap', 'Confirmation', 'Editor', 'Font and Scrolling', 'Code Intelligence', 'Diff & Merge', 'Build and Run', 'Languages', 'SDK', 'Version Control', 'Git', 'Commit', 'Changelists', 'Shelf', 'Log', 'Directory Mappings', 'Tools', 'Opening Files', 'AI Access']);
    await shot(page, 'settings-appearance');
    const go = (name) => dialog(page).getByRole('treeitem', { name, exact: true }).click();
    await go('System');
    await dialog(page).getByText('When another project is opened:').waitFor();
    await shot(page, 'settings-system');
    await go('Opening Files');
    await dialog(page).getByText('External editor:').waitFor();
    await shot(page, 'settings-opening');
    // 搜旧的说法也找得到。
    await dialog(page).locator('input').first().fill('codex');
    await until(async () => (await nav(page)).includes('Opening Files') && !(await nav(page)).includes('Git'), 'search');
  }, { project: shop(), platform: 'windows' }));
