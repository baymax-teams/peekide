import { expect, it } from 'vitest';
import { HTTP_FILE, pretty } from './http';

it('JSON 排版，不改动大整数', () => {
  expect(pretty('{"a":[1]}', 'application/json')).toBe('{\n  "a": [\n    1\n  ]\n}');
  expect(pretty('{"id":12345678901234567890}', 'application/json')).toBe('{"id":12345678901234567890}');
  expect(pretty('{"id":"12345678901234567890"}', '')).toContain('\n');
  expect(pretty('{oops', 'application/json')).toBe('{oops');
  expect(pretty('<a>', 'text/html')).toBe('<a>');
  expect([HTTP_FILE.test('a/b.http'), HTTP_FILE.test('x.https')]).toEqual([true, false]);
});
