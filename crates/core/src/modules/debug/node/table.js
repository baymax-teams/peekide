// 在被调试的程序里运行，不留下任何东西；翻页用的值由调试器留着，程序继续运行就放掉。返回一个表格类的值的一页，JSON 文字。不触发取值方法。
((x, start, count, width) => {
  const own = (o, k) => {
    const d = Object.getOwnPropertyDescriptor(o, k);
    return d ? ('value' in d ? d.value : GETTER) : MISSING;
  };
  const GETTER = { toString: () => '(…)' }, MISSING = { toString: () => '' };
  const plain = (v) => typeof v === 'object' && v !== null && !(v instanceof Date || v instanceof RegExp || v instanceof Error || v instanceof Map || v instanceof Set);
  const short = (v) => (Array.isArray(v) ? `Array(${v.length})` : plain(v) ? '{…}' : text(v));
  const text = (v) => {
    let s;
    try {
      if (typeof v === 'string') s = v;
      else if (v === GETTER || v === MISSING || typeof v !== 'object' || v === null) s = typeof v === 'function' ? `ƒ ${v.name}` : String(v);
      else if (v instanceof Date) s = isNaN(v) ? 'Invalid Date' : v.toISOString();
      else if (v instanceof Map || v instanceof Set) s = `${v.constructor.name}(${v.size})`;
      else if (Array.isArray(v)) s = `[${v.slice(0, 20).map(short).join(', ')}${v.length > 20 ? ', …' : ''}]`;
      else if (plain(v)) {
        const keys = Object.keys(v);
        s = `{${keys.slice(0, 20).map((k) => `${k}: ${short(own(v, k))}`).join(', ')}${keys.length > 20 ? ', …' : ''}}`;
      } else s = String(v);
    } catch (e) {
      s = `<${e?.name ?? 'Error'}>`;
    }
    s = s.length > 300 ? `${s.slice(0, 300)}…` : s;
    return s.toWellFormed ? s.toWellFormed() : s.replace(/[\ud800-\udfff]/g, (c, i) => (/[\ud800-\udbff][\udc00-\udfff]/.test(s.slice(i, i + 2)) || /[\ud800-\udbff][\udc00-\udfff]/.test(s.slice(i - 1, i + 1)) ? c : '\ufffd'));
  };
  const number = (v) => typeof v === 'number' || typeof v === 'bigint';
  const type = x?.constructor?.name ?? typeof x;
  const fail = () => JSON.stringify({ error: 'kind', type });
  if (typeof x !== 'object' || x === null) return fail();

  let total, index, items, first;
  const take = (it, from, to) => {
    const r = [];
    let i = 0;
    for (const v of it) {
      if (i >= to) break;
      if (i++ >= from) r.push(v);
    }
    return r;
  };
  const end = start + count;
  if (Array.isArray(x) || (ArrayBuffer.isView(x) && !(x instanceof DataView))) {
    total = x.length;
    items = Array.from({ length: Math.max(0, Math.min(end, total) - start) }, (_, i) => own(x, start + i));
    first = Array.from({ length: Math.min(1000, total) }, (_, i) => own(x, i));
  } else if (x instanceof Set) [total, items, first] = [x.size, take(x, start, end), take(x, 0, 1000)];
  else if (x instanceof Map) {
    [total, items, first] = [x.size, take(x.values(), start, end), take(x.values(), 0, 1000)];
    index = take(x.keys(), start, end);
  } else if (plain(x)) {
    const keys = Object.keys(x);
    index = keys.slice(start, end);
    [total, items, first] = [keys.length, index.map((k) => own(x, k)), keys.slice(0, 1000).map((k) => own(x, k))];
  } else return fail();
  index ??= items.map((_, i) => start + i);

  // 每一项都有字段的，字段就是列；否则只有“值”一列。
  const rows = first.length > 0 && first.every((v) => plain(v) && v !== GETTER && v !== MISSING);
  const columns = rows ? [...new Set(first.flatMap((v) => Object.keys(v)))] : [];
  const shown = columns.slice(0, width);
  const cells = columns.length ? items.map((v) => shown.map((k) => (plain(v) ? own(v, k) : MISSING))) : items.map((v) => [v]);
  const names = columns.length ? shown : ['value'];
  return JSON.stringify({
    type, total, width: columns.length || 1, columns: names.map(text),
    numeric: names.map((_, i) => cells.length > 0 && cells.every((r) => number(r[i]) || r[i] == null || r[i] === MISSING)),
    index: index.map(text), rows: cells.map((r) => r.map(text)),
  });
})
