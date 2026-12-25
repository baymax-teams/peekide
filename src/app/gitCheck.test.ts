import { expect, it } from 'vitest';
import { gitProblem } from './gitCheck';

const git = (error: string) => ({ path: 'C:\\no\\git.exe', version: '', ok: false, tooOld: false, error });

it('找不到 git：各系统、各语言的说法都认得', () => {
  for (const e of ['No such file or directory (os error 2)', '系统找不到指定的文件。 (os error 2)', '系统找不到指定的路径。 (os error 3)', 'program not found'])
    expect(gitProblem(git(e))?.title, e).toMatch(/not installed|未安装/);
  expect(gitProblem(git('拒绝访问。 (os error 5)'))?.title).toMatch(/Cannot Run|无法运行/);
  expect(gitProblem({ ...git(''), ok: true })).toBeNull();
});
