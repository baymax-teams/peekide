import { expect, it } from 'vitest';
import { findLinks, foldFrames, isFrame } from './links';

const files = (l: string) => findLinks(l).map((x) => (x.kind === 'file' ? `${l.slice(x.from, x.to)} → ${x.file}:${x.line}` : x.url));

it('各种写法的源码位置', () => {
  expect(files('\tat demo.shop.Main$Inner.run(Main.java:42)')).toEqual(['Main.java:42 → demo/shop/Main.java:41']);
  expect(files('\tat java.base/java.lang.Thread.run(Thread.java:833)')).toEqual(['Thread.java:833 → java/lang/Thread.java:832']);
  expect(files('\tat app//x.Y.z(Y.java:1) ~[spring-core-5.3.jar:5.3]')).toEqual(['Y.java:1 → x/Y.java:0']);
  expect(files('\tat sun.reflect.X.invoke0(Native Method)')).toEqual([]);
  expect(files('  File "D:\\a b\\job.py", line 7, in <module>')).toEqual(['D:\\a b\\job.py → D:\\a b\\job.py:6']);
  expect(files('[ERROR] /D:/x/Foo.java:[12,34] 找不到符号')).toEqual(['D:/x/Foo.java:[12,34] → D:/x/Foo.java:11']);
  expect(files('src/a.ts(12,5): error TS2304')).toEqual(['src/a.ts(12,5) → src/a.ts:11']);
  expect(files('  --> src/main.rs:3:5')).toEqual(['src/main.rs:3:5 → src/main.rs:2']);
  expect(files('./cmd/a.go:9:2: undefined: x')).toEqual(['./cmd/a.go:9:2 → ./cmd/a.go:8']);
  expect(files('    at run (D:\\p\\x.js:10:3)')).toEqual(['D:\\p\\x.js:10:3 → D:\\p\\x.js:9']);
});

it('网址去掉句末标点，时间与版本号不是文件', () => {
  expect(files('Local: http://localhost:5173/, see (https://a.b/c_(d)).')).toEqual(['http://localhost:5173/', 'https://a.b/c_(d)']);
  expect(files('12:30:05 INFO v1.2.3:4 started on 127.0.0.1:8080')).toEqual([]);
});

it('折叠框架内部的调用，第一帧与自己的代码留着', () => {
  const t = ['java.lang.X: boom', '\tat java.util.A.a(A.java:1)', '\tat java.util.B.b(B.java:2)', '\tat java.util.C.c(C.java:3)', '\tat java.util.D.d(D.java:3)', '\tat demo.Main.x(Main.java:5)', '\tat o.s.E.e(E.java:1)', '\tat o.s.F.f(F.java:1)', 'Caused by: y', '\tat a.b.C.d(Unknown Source)'];
  expect(t.map(isFrame)).toEqual([false, true, true, true, true, true, true, true, false, true]);
  expect(foldFrames(t, 10, (l) => l.includes('demo.'))).toEqual([{ first: 12, last: 14 }]);
  expect(foldFrames(t, 1, (l) => l.includes('demo.'), 2)).toEqual([{ first: 3, last: 5 }, { first: 7, last: 8 }]);
});
