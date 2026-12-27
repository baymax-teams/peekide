// 由 SlimStudio 在“调试”启动时通过 NODE_OPTIONS 带进每个 Node 进程：打开调试口，登记地址，等调试器连上再往下走。
'use strict';
(() => {
  const dir = process.env.SLIMSTUDIO_DEBUG_DIR;
  const fs = require('fs');
  // 调试已经结束或断开时目录不在了，之后启动的进程照常运行。
  if (!dir || !fs.existsSync(dir)) return;
  let worker = false;
  try {
    worker = !require('worker_threads').isMainThread;
  } catch {}
  if (worker) return;
  const main = String(process.argv[1] || '').replace(/\\/g, '/');
  // 包管理器自己不用调试，它启动的程序才是。
  if (/\/node_modules\/(npm|pnpm|yarn|corepack)\/|\/(npm|npx|pnpm|pnpx|yarn|yarnpkg|corepack)(-cli)?(\.c?js|\.mjs)?$|\/\.yarn\/releases\//i.test(main)) return;
  const inspector = require('inspector');
  if (typeof inspector.waitForDebugger !== 'function') {
    process._rawDebug('SlimStudio: Node.js 12.7 or later is required for debugging / 调试需要 Node.js 12.7 或更高版本');
    return;
  }
  try {
    if (!inspector.url()) inspector.open(0, '127.0.0.1', false);
    const file = `${dir}/${process.pid}`;
    fs.writeFileSync(`${file}.tmp`, JSON.stringify({ url: inspector.url(), pid: process.pid, main: process.argv[1] || '' }));
    fs.renameSync(`${file}.tmp`, `${file}.json`);
    inspector.waitForDebugger();
  } catch (e) {
    process._rawDebug(`SlimStudio: ${e && e.message}`);
    return;
  }

  // 带 source map 的 CommonJS 模块编译之前等一下，让调试器把源文件里的断点换算成这个模块里的位置。
  // tsx、ts-node、babel 转换过的代码也会经过这里。ES 模块由 V8 自己通知。
  // 不能用 debugger 语句停下来等：那会打断用户正在进行的单步。
  const cell = new Int32Array(new SharedArrayBuffer(4));
  let count = 0;
  const loading = (file, map) => {
    const tell = globalThis.__slimstudio;
    if (typeof tell !== 'function') return;
    const done = `${dir}/${process.pid}-${++count}`;
    tell(JSON.stringify({ load: file, map, done }));
    for (let i = 0; i < 2000; i++) {
      Atomics.wait(cell, 0, 0, 1);
      if (fs.existsSync(done)) return void fs.unlinkSync(done);
      // 调试已经断开。
      if (i % 50 === 49 && !fs.existsSync(dir)) return;
    }
  };
  const Module = require('module');
  const compile = Module.prototype._compile;
  Module.prototype._compile = function (content, file, ...rest) {
    if (typeof content === 'string' && typeof file === 'string' && !/[\\/]node_modules[\\/]/.test(file)) {
      const at = content.lastIndexOf('sourceMappingURL=');
      if (at > 0) loading(file, content.slice(at + 17).split(/[\s'"*]/, 1)[0]);
    }
    return compile.call(this, content, file, ...rest);
  };
})();
