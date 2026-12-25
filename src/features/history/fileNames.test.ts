import { expect, it } from 'vitest';
import { freeName, isJavaName, javaFile, javaPackage, nameError, stemRange } from './fileNames';

it('名称检查', () => {
  for (const ok of ['a.txt', 'a/b/c', '.gitignore', '中文 名.md']) expect(nameError(ok, true), ok).toBeNull();
  for (const bad of ['', ' ', 'a//b', '..', 'a/..', '.git', '.GIT/x', 'a:b', 'a?', 'con', 'NUL.txt', 'a.', 'a\\b']) expect(nameError(bad, true), bad).not.toBeNull();
  expect(nameError('a:b', false)).toBeNull();
});

it('改名选区与自动换名', () => {
  expect(stemRange('a.b.txt', false)).toEqual([0, 3]);
  expect(stemRange('.gitignore', false)).toEqual([0, 10]);
  expect(stemRange('v1.2', true)).toEqual([0, 4]);
  expect(freeName('a.txt', false, new Set(['a.txt', 'a (2).txt']))).toBe('a (3).txt');
  expect(freeName('A.txt', false, new Set(['a.txt']))).toBe('A (2).txt');
  expect(freeName('b', true, new Set(['a']))).toBe('b');
});

it('Java 类的包与内容', () => {
  expect(javaPackage('api/src/main/java/com/shop')).toBe('com.shop');
  expect(javaPackage('src/main/java')).toBe('');
  expect(javaPackage('src/demo')).toBe('demo');
  expect(javaPackage('src/main/resources')).toBeNull();
  expect(javaFile('src/main/java/com', 'dao.UserMapper', 'interface')).toEqual({ path: 'src/main/java/com/dao/UserMapper.java', text: 'package com.dao;\n\npublic interface UserMapper {\n}\n' });
  expect(javaFile('src/main/java', 'P', 'record').text).toBe('public record P() {\n}\n');
  expect([isJavaName('a.B'), isJavaName('1a'), isJavaName('a-b'), isJavaName('订单')]).toEqual([true, false, false, true]);
});
