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
