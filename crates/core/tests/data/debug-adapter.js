// 假的调试适配器：照真的那样应答（实测记录在开发文档 35）。只有一个线程，按行号从小到大停在各个断点上，`at` 是现在的位置。
// crates/core/tests/debug_declared.rs 与 tests/e2e/ext.test.mjs 共用。
const http = require('http');
let buf = Buffer.alloc(0), seq = 1, uri = '', file = '', points = [], next = 1, tid = 1, at = null, answers = {};
const out = (m) => { const b = JSON.stringify({ seq: seq++, ...m }); process.stdout.write(`Content-Length: ${Buffer.byteLength(b)}\r\n\r\n${b}`); };
const event = (event, body = {}) => out({ type: 'event', event, body });
// 应用那边的控制台里看得到我们做了什么。
const tell = (what) => http.get(uri + what).on('error', () => {});
const stop = (reason, line, column = 1, more = {}) => { at = { line, column }; event('stopped', { reason, threadId: tid, allThreadsStopped: false, ...more }); };
const run = () => {
  const p = points.filter((p) => p.line > (at?.line ?? 0)).sort((a, b) => a.line - b.line)[0];
  if (p) return stop('breakpoint', p.line);
  if (!at || at.line < 90) return stop('exception', 90, 1, { text: 'StateError (Bad state: x (1))\n\n#0  tick (a:1:2)\n' });
  at = null;
};
const how = {
  initialize: () => { setImmediate(() => event('initialized')); return { supportsConfigurationDoneRequest: true }; },
  attach: (a) => { uri = a.vmServiceUri; tell(`attach?${a.evaluateToStringInDebugViews}`); out({ type: 'request', command: 'runInTerminal', arguments: {} }); setImmediate(() => { event('thread', { reason: 'started', threadId: tid }); stop('entry', 0); }); },
  setBreakpoints: (a) => {
    file = a.source.path; points = a.breakpoints.map((b) => ({ ...b, id: next++ }));
    // 落实的通知紧跟着应答，第 60 行没有代码。
    setImmediate(() => points.filter((p) => p.line !== 60).forEach((p) => event('breakpoint', { reason: 'changed', breakpoint: { id: p.id, line: p.line, verified: true } })));
    return { breakpoints: points.map((p) => ({ id: p.id, verified: false, reason: 'pending' })) };
  },
  setExceptionBreakpoints: (a) => void tell(`filters?${a.filters}`),
  configurationDone: () => {}, threads: () => ({ threads: [{ id: tid, name: 'main' }] }),
  stackTrace: () => ({ stackFrames: at && at.line ? [{ id: 7, name: 'Cart.total', line: at.line, column: at.column, source: { path: file } }, { id: 8, name: '<asynchronous gap>', line: 0, column: 0, presentationHint: 'label' }] : [], totalFrames: at && at.line ? 2 : 0 }),
  continue: () => void setImmediate(run),
  // 一行里有三处调用，每处停一次。
  next: () => void setImmediate(() => (at.column < 3 ? stop('step', at.line, at.column + 1) : stop('step', at.line + 1))),
  pause: (a) => { if (a.threadId !== tid) throw new Error(`no thread ${a.threadId}`); setImmediate(() => stop('pause', 0)); },
  evaluate: (a) => { if (a.expression === 'bad') throw Object.assign(new Error(), { body: { error: { id: 1, format: '{message}', variables: { message: "x:1:8: Error: Undefined name 'bad'.\nbad\n^^^" } } } }); return { result: `${a.context} ${a.expression}`, variablesReference: 0 }; },
  scopes: () => ({ scopes: [{ name: 'Locals', variablesReference: 1 }, { name: 'Globals', variablesReference: 2 }] }),
  variables: (a) => ({ variables: a.variablesReference === 1 ? [{ name: 'long', value: '"abc…"', evaluateName: 'long', variablesReference: 0 }] : [] }),
  disconnect: () => { tell('bye'); setTimeout(() => process.exit(0), 50); },
};
process.stdin.on('data', (d) => {
  buf = Buffer.concat([buf, d]);
  for (;;) {
    const i = buf.indexOf('\r\n\r\n'); if (i < 0) return;
    const n = +/Content-Length: (\d+)/.exec(buf.subarray(0, i))[1]; if (buf.length < i + 4 + n) return;
    const m = JSON.parse(buf.subarray(i + 4, i + 4 + n)); buf = buf.subarray(i + 4 + n);
    if (m.type === 'response') { tell(`answer?${m.success}`); continue; }
    try {
      if (m.command === 'evaluate' && m.arguments.expression === 'restart') { setImmediate(() => { event('thread', { reason: 'exited', threadId: tid }); at = null; event('thread', { reason: 'started', threadId: ++tid }); stop('entry', 0); }); out({ type: 'response', request_seq: m.seq, command: m.command, success: true, body: { result: 'ok' } }); continue; }
      out({ type: 'response', request_seq: m.seq, command: m.command, success: true, body: how[m.command](m.arguments ?? {}) });
    } catch (e) { out({ type: 'response', request_seq: m.seq, command: m.command, success: false, message: e.message, body: e.body }); }
  }
}).on('end', () => process.exit(0));
