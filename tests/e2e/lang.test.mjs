// 代码理解：内置的类型推断；语言服务器的打开、补全、自动导入、悬停、查用法、看库里的代码。
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { action, env, open, setup, shot, teardown, temp, until } from './shell-lib.mjs';

before(() => setup());
after(teardown);

const write = (dir, f, t) => (fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true }), fs.writeFileSync(path.join(dir, f), t));
async function start(page, dir, file) {
  await page.evaluate(async (d) => (await import('/src/app/projects.ts')).openProjectPath(d, 'this'), dir);
  await page.locator('[data-files-tree]').getByRole('treeitem').first().waitFor({ timeout: 15000 });
  const root = await page.evaluate(async () => (await import('/src/state/project.ts')).useProject.getState().project.path);
  const show = (f, line, column) => page.evaluate(async ([root, path, line, column]) => (await import('/src/features/search/nav.ts')).jump({ root, path }, line, column), [root, f, line, column]);
  const editor = page.locator('[data-editor-active]');
  await show(file);
  await editor.locator('.cm-line').first().waitFor();
  /** 光标移到第 line 行第 column 列（从 0 起）。 */
  const goto = async (f, line, column) => {
    await show(f, line, column);
    await page.waitForTimeout(150);
  };
  return { editor, goto, options: () => page.locator('.cm-tooltip-autocomplete li .cm-completionLabel').allTextContents(), tab: () => page.locator('[role=tab][aria-selected=true]').first().textContent() };
}

test('跳到一个文件后马上打字：字落在要去的地方，不在文件开头，也不在原来的位置', async () => {
  const dir = temp('跳转 打字');
  write(dir, 'a.txt', 'a0\na1\na2\n');
  write(dir, 'b.txt', 'b0\nb1\nb2\n');
  const { id } = await env().rpc('project.open', { path: dir });
  await open(async (page) => {
    const e = await start(page, dir, 'a.txt');
    // 电脑忙的时候，下一帧来得很慢。
    await page.evaluate(() => {
      const next = window.requestAnimationFrame.bind(window);
      window.requestAnimationFrame = (f) => setTimeout(() => next(f), 400);
    });
    const text = async () => (await e.editor.locator('.cm-line').allTextContents()).slice(0, 3).join('|');
    const go = async (f, line, column) => {
      await page.evaluate(async ([root, path, line, column]) => (await import('/src/features/search/nav.ts')).jump({ root, path }, line, column), [dir, f, line, column]);
      await page.locator('[role=tab][aria-selected=true]', { hasText: f }).waitFor();
      await e.editor.locator('.cm-content:focus').waitFor();
    };
    await go('b.txt', 1, 1);
    await page.keyboard.type('X');
    assert.equal(await text(), 'b0|bX1|b2');
    // 已经开着的文件换个位置，也一样。
    await go('b.txt', 2, 2);
    await page.keyboard.type('Y');
    assert.equal(await text(), 'b0|bX1|b2Y');
    // 晚到的那一帧只管滚动，不能把光标又挪走。
    await page.waitForTimeout(700);
    await page.keyboard.type('Z');
    assert.equal(await text(), 'b0|bX1|b2YZ');
  });
  await env().rpc('project.close', { project: id });
});

test('没有语言服务器：点号后列出成员，跳到类型对的那个定义', async () => {
  const dir = temp('理解 java');
  write(dir, 'src/shop/Order.java', 'package shop;\n\npublic class Order {\n    private int qty;\n    public int total(int times) { return qty * times; }\n    public Order copy() { return this; }\n}\n');
  write(dir, 'src/old/Order.java', 'package old;\n\npublic class Order {\n    public int total(int times) { return 0; }\n    public void legacy() {}\n}\n');
  write(dir, 'src/shop/App.java', 'package shop;\n\npublic class App {\n    void run(Order given) {\n        given.copy().total(2);\n        \n    }\n}\n');
  const { id } = await env().rpc('project.open', { path: dir });
  await open(async (page) => {
    const e = await start(page, dir, 'src/shop/App.java');
    await e.goto('src/shop/App.java', 5, 8);
    await page.keyboard.type('given.', { delay: 30 });
    await until(async () => (await e.options()).join() === 'copy,total', 'members');
    await shot(page, 'lang-members');
    await page.keyboard.type('to', { delay: 30 });
    await until(async () => (await e.options()).join() === 'total', 'filtered');
    await page.waitForTimeout(120);
    await page.keyboard.press('Enter');
    await until(async () => (await e.editor.locator('.cm-line').nth(5).textContent()).trim() === 'given.total', 'accepted');
    // 两个包里都有 Order.total。
    await e.goto('src/shop/App.java', 4, 22);
    await action(page, 'go.definition');
    await until(async () => (await e.editor.locator('.cm-line').first().textContent()) === 'package shop;' && (await e.editor.locator('.cm-line').nth(2).textContent()).includes('class Order'), 'definition');
  });
  await env().rpc('project.close', { project: id });
});

test('在别处打开过的语言服务器，第一次在这个项目里用到时先问', async (t) => {
  const modules = path.resolve('node_modules');
  if (!fs.existsSync(path.join(modules, 'typescript'))) return t.skip('没有 TypeScript');
  const dir = temp('理解 询问');
  write(dir, 'a.ts', 'const a = new Date();\na.getTime();\n');
  fs.symlinkSync(modules, path.join(dir, 'node_modules'), 'junction');
  const { id } = await env().rpc('project.open', { path: dir });
  await env().rpc('lang.setEnabled', { server: 'typescript', enabled: true });
  const state = async () => (await env().rpc('lang.status', { project: id })).find((s) => s.server === 'typescript').state;
  await open(async (page) => {
    await start(page, dir, 'a.ts');
    await page.getByText('Use TypeScript in “理解 询问”?').waitFor({ timeout: 10000 });
    assert.equal(await state(), 'ask');
    await shot(page, 'lang-ask');
    await page.getByRole('button', { name: 'Use It' }).click();
    await until(async () => ['starting', 'busy', 'ready'].includes(await state()), 'started');
  }, { settings: { languages: { servers: ['typescript'] } } });
  await env().rpc('lang.setEnabled', { server: 'typescript', enabled: false });
  await env().rpc('project.close', { project: id });
});

test('语言服务器：在设置里打开，补全与自动导入、悬停、查用法、标准库只读', async (t) => {
  const modules = path.resolve('node_modules');
  if (!fs.existsSync(path.join(modules, 'typescript'))) return t.skip('没有 TypeScript');
  const dir = temp('理解 ts');
  write(dir, 'tsconfig.json', '{"compilerOptions": {"strict": true, "module": "esnext", "moduleResolution": "bundler", "types": []}}');
  write(dir, 'lib.ts', '/** 只留下还有货的。 */\nexport const inStock = <T extends { qty: number }>(xs: T[]) => xs.filter((x) => x.qty > 0);\n');
  write(dir, 'main.ts', "import { inStock } from './lib';\n\nconst got = inStock([{ qty: 1, made: new Date() }]);\nconsole.log(got[0].made.getTime());\n");
  write(dir, 'other.ts', 'export {};\n\n');
  fs.symlinkSync(modules, path.join(dir, 'node_modules'), 'junction');
  const { id } = await env().rpc('project.open', { path: dir });
  await open(async (page) => {
    const e = await start(page, dir, 'main.ts');
    // 对话框关闭之前它不会返回。
    await page.evaluate(() => void import('/src/services.ts').then((m) => m.services.openSettings('lang')));
    const dialog = page.getByRole('dialog');
    // 全新的数据目录，要实际运行几个程序问版本；电脑忙时要好几秒。
    await dialog.getByText('TypeScript 7').first().waitFor({ timeout: 20000 });
    const box = dialog.getByRole('checkbox', { name: 'JavaScript / TypeScript' });
    await box.click();
    await dialog.getByText(/TypeScript 7\.[\d.]+ · from the project · (Running|Starting|Starts)/).waitFor({ timeout: 20000 });
    await shot(page, 'lang-settings');
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'detached' });

    // 等不到时把服务器每次怎么回答的写出来。
    const said = [];
    const note = async (r) => {
      const q = r.url().endsWith('/rpc') && r.request().postDataJSON();
      if (!q || !/^lang\.(open|complete)$/.test(q.cmd)) return;
      const t = r.request().timing(), a = JSON.parse(await r.text()).ok;
      said.push(`${q.cmd} ${q.args.file.path} “${q.args.typed ?? ''}” ${Math.round(t.responseEnd)}ms → ${a?.items ? `${a.items.length}${a.incomplete ? ' incomplete' : ''} ${a.items.slice(0, 3).map((i) => i.label)}` : a}`);
    };
    page.on('response', note);
    const listed = (ok, what) =>
      until(async () => ok(await e.options()), what, 20000).catch(async (x) => {
        const now = await e.editor.locator('.cm-content').innerText();
        const more = `\n${said.join('\n') || '一次也没有问'}\n编辑器里：${JSON.stringify(now)}，列表里：${(await e.options()).slice(0, 8)}`;
        // 报告打印的是 stack，它在创建时就定下了。
        x.message += more;
        x.stack += more;
        throw x;
      });

    // 还没起来时用内置的推断顶着，答不出泛型。
    await until(async () => (await env().rpc('lang.status', { project: id })).find((x) => x.server === 'typescript').state === 'ready', 'ready', 30000);
    // 泛型推出来的成员。
    await e.goto('main.ts', 3, 0);
    await page.keyboard.type('got[0].', { delay: 30 });
    await listed((l) => l.slice().sort().join() === 'made,qty', 'generic members');
    await page.keyboard.press('Escape');
    for (let i = 0; i < 7; i++) await page.keyboard.press('Backspace');

    // 自动导入。
    await e.goto('other.ts', 1, 0);
    await page.keyboard.type('inSto', { delay: 40 });
    await listed((l) => l.includes('inStock'), 'auto import candidate');
    page.off('response', note);
    await page.waitForTimeout(150);
    await shot(page, 'lang-import');
    await page.keyboard.press('Enter');
    await until(async () => (await e.editor.locator('.cm-content').textContent()).includes("from './lib'") || (await e.editor.locator('.cm-content').textContent()).includes('from "./lib"'), 'import added');

    // 悬停说明。
    await e.goto('main.ts', 2, 14);
    // 光标就在这个词上，用它的位置找鼠标该停的地方。
    const at = await e.editor.locator('.cm-cursor-primary, .ged-caret').first().boundingBox();
    await page.mouse.move(at.x + 14, at.y + 8);
    await page.mouse.move(at.x + 18, at.y + 9, { steps: 3 });
    await page.locator('.lang-doc').getByText('只留下还有货的').waitFor({ timeout: 10000 });
    await shot(page, 'lang-hover');
    await page.mouse.move(5, 5);

    // 查用法：只列真正用到的地方。
    await e.goto('main.ts', 2, 14);
    await action(page, 'go.usages');
    const find = page.locator('[data-tool-window=search]');
    await find.getByText('Usages of “inStock”').waitFor();
    await find.getByText(/matches in 3 files/).waitFor();
    await shot(page, 'lang-usages');
    await find.getByRole('button', { name: 'Back to Find' }).click();
    await find.getByLabel('Find', { exact: true }).waitFor();

    // 标准库里的定义：打开来看，不能改。
    await e.goto('main.ts', 3, 28);
    await action(page, 'go.definition');
    await page.getByRole('tab', { name: /lib\.es5\.d\.ts/ }).waitFor({ timeout: 10000 });
    await until(async () => (await e.editor.locator('.cm-content').getAttribute('contenteditable')) === 'false' || (await e.editor.locator('.cm-content').getAttribute('aria-readonly')) === 'true', 'read only');
  });
  await env().rpc('project.close', { project: id });
});
