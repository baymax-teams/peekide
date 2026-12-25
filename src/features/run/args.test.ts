import { expect, it } from 'vitest';
import { envText, joinArgs, parseEnv, secretNames, splitArgs } from './args';

it('参数往返不变', () => {
  for (const list of [['a', 'b c', '--x=1 2', '"q"', ''], ['中 文', 'C:\\dir\\'], []]) expect(splitArgs(joinArgs(list))).toEqual(list);
  expect(splitArgs('  -Dx="a b"  -y ')).toEqual(['-Dx=a b', '-y']);
});

it('环境变量按行书写，值里可以有等号', () => {
  expect(parseEnv('A=1\n# B=2\nURL=http://x?a=b\n\nbad')).toEqual({ A: '1', URL: 'http://x?a=b' });
  expect(envText({ A: '1', B: '' })).toBe('A=1\nB=');
});

it('提醒把密钥放到别处', () => {
  expect(secretNames({ DB_PASSWORD: 'x', API_KEY: '${env:API_KEY}', TOKEN: '', PORT: '1' })).toEqual(['DB_PASSWORD']);
});
