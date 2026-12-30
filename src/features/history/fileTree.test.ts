import { expect, it } from 'vitest';
import { buildTree, nodeId } from './fileTree';

it('懒加载占位、忽略目录、错误', () => {
  const dirs = new Map<string, any>([
    [nodeId('/r', ''), { entries: [{ name: 'src', path: 'src', kind: 'directory' }, { name: 'bad', path: 'bad', kind: 'directory' }, { name: 'dist', path: 'dist', kind: 'directory', ignored: true }, { name: 'a.log', path: 'a.log', kind: 'file', ignored: true }, { name: 'z.ts', path: 'z.ts', kind: 'file' }] }],
    [nodeId('/r', 'bad'), { error: 'boom' }],
  ]);
  const roots = [{ root: '/r', name: 'r' }];
  const [root] = buildTree(roots, dirs);
  expect(root.children!.map((n) => [n.name, n.kind, !!n.ignored, n.children?.map((c) => c.kind)])).toEqual([
    ['src', 'directory', false, ['loading']],
    ['bad', 'directory', false, ['error']],
    ['dist', 'directory', true, ['loading']],
    ['a.log', 'file', true, undefined],
    ['z.ts', 'file', false, undefined],
  ]);
  expect(buildTree(roots, dirs, false)[0].children!.map((n) => n.name)).toEqual(['src', 'bad', 'z.ts']);
});

it('只有一个子目录的各层并成一行：包名用点，停在源码根', () => {
  const dir = (path: string, only: string[]) => ({ name: path.split('/').pop()!, path, kind: 'directory', only });
  const dirs = new Map<string, any>([
    [nodeId('/r', ''), { entries: [dir('app', ['src', 'main', 'java', 'com', 'shop']), dir('docs', ['zh', 'guide']), dir('src', ['com', 'old'])] }],
    [nodeId('/r', 'app/src/main/java'), { entries: [dir('app/src/main/java/com', ['shop'])] }],
    [nodeId('/r', 'app/src/main/java/com/shop'), { entries: [{ name: 'A.java', path: 'app/src/main/java/com/shop/A.java', kind: 'file' }] }],
  ]);
  const roots = [{ root: '/r', name: 'r' }];
  dirs.set(nodeId('/r', 'src'), { entries: [dir('src/com', ['old'])] });
  const [app, docs, src] = buildTree(roots, dirs, true, true)[0].children!;
  expect([app.name, app.path, app.aliases]).toEqual(['app/src/main/java', 'app/src/main/java', ['app/src/main', 'app/src', 'app'].map((p) => nodeId('/r', p))]);
  expect([docs.name, docs.id]).toEqual(['docs/zh/guide', nodeId('/r', 'docs/zh/guide')]);
  expect([src.name, src.aliases, src.children!.map((n) => n.name)]).toEqual(['src', undefined, ['com.old']]);
  const [shop] = app.children!;
  expect([shop.name, shop.path, shop.children!.map((n) => n.name)]).toEqual(['com.shop', 'app/src/main/java/com/shop', ['A.java']]);
  // 关掉时照旧一层一行。
  expect(buildTree(roots, dirs)[0].children!.map((n) => [n.name, n.aliases])).toEqual([['app', undefined], ['docs', undefined], ['src', undefined]]);
});
