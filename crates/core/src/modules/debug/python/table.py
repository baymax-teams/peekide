# Runs inside the debugged program, in a namespace of its own: nothing is imported into or left in the user's code.
# Any Python 3, and only ASCII here. `table` returns one page of a table-like value as JSON.
class Raw:
    # The debugger shows strings quoted and escaped; an object it shows as is.
    def __init__(self, text):
        self.text = text

    def __repr__(self):
        return self.text


def held():
    # In the debugger's own package, which every program it debugs has loaded.
    import sys
    return sys.modules['_pydevd_bundle'].__dict__.setdefault('_peekide_held', {})


def hold(x, stop, n):
    # Keeps the value for the next pages: evaluating again could give another one, and repeat what it does.
    values = held()
    for k in [k for k in values if k[0] != stop]:
        del values[k]
    values[stop, n] = x


def table(x, start, count, width):
    import json
    import reprlib
    from itertools import islice

    nested = reprlib.Repr()
    nested.maxlist = nested.maxtuple = nested.maxdict = nested.maxset = 20
    nested.maxstring = nested.maxother = 120

    def text(v):
        try:
            s = v if isinstance(v, str) else nested.repr(v) if isinstance(v, (list, tuple, dict, set)) else str(v)
        except Exception as e:
            s = '<' + type(e).__name__ + '>'
        s = s if len(s) <= 300 else s[:300] + '\u2026'
        return s.encode('utf-8', 'replace').decode('utf-8')

    def number(v):
        return isinstance(v, (int, float)) and not isinstance(v, bool)

    def out(total, wide, columns, numeric, index, rows):
        return json.dumps({
            'type': type(x).__name__, 'total': total, 'width': wide, 'columns': [text(c) for c in columns], 'numeric': list(numeric),
            'index': [text(i) for i in index], 'rows': [[text(v) for v in r] for r in rows],
        })

    end = start + count
    module = type(x).__module__.split('.')[0]
    if module == 'pandas' and hasattr(x, 'iloc'):
        part = x.iloc[start:end]
        if len(x.shape) == 1:
            return out(len(x), 1, ['value' if x.name is None else x.name], [x.dtype.kind in 'iufc'], part.index, ([v] for v in part))
        part = part.iloc[:, :width]
        kinds = [t.kind in 'iufc' for t in part.dtypes]
        return out(len(x), x.shape[1], part.columns, kinds, part.index, part.itertuples(index=False, name=None))
    if module == 'pandas' and hasattr(x, 'dtype'):
        x = x.to_numpy() if hasattr(x, 'to_numpy') else x
        module = 'numpy'
    if module == 'numpy' and hasattr(x, 'shape'):
        if len(x.shape) not in (1, 2):
            return json.dumps({'error': 'shape', 'type': str(x.shape)})
        number_kind = x.dtype.kind in 'iufc'
        index = range(start, min(end, len(x)))
        if len(x.shape) == 1:
            return out(len(x), 1, ['value'], [number_kind], index, ([v] for v in x[start:end]))
        part = x[start:end, :width]
        return out(len(x), x.shape[1], range(part.shape[1]), [number_kind] * part.shape[1], index, part)

    if isinstance(x, dict):
        page = list(islice(x.items(), start, end))
        index, items, first = [k for k, _ in page], [v for _, v in page], list(islice(x.values(), 1000))
    elif isinstance(x, (str, bytes)) or not (hasattr(x, '__len__') and hasattr(x, '__iter__')):
        return json.dumps({'error': 'kind', 'type': type(x).__name__})
    else:
        items = list(x[start:end]) if isinstance(x, (list, tuple)) else list(islice(iter(x), start, end))
        index, first = range(start, start + len(items)), list(islice(iter(x), 1000))

    # A list of records: every item offers the same kind of named or numbered fields.
    def fields(v):
        if isinstance(v, dict):
            return list(v)
        if hasattr(type(v), '__dataclass_fields__'):
            return list(type(v).__dataclass_fields__)
        if isinstance(v, tuple) and hasattr(type(v), '_fields'):
            return list(type(v)._fields)
        return list(range(len(v))) if isinstance(v, (list, tuple)) else None

    def field(v, k):
        try:
            return v[k] if isinstance(v, dict) or isinstance(k, int) else getattr(v, k)
        except (KeyError, IndexError, AttributeError):
            return missing

    missing = type('missing', (), {'__str__': lambda self: ''})()
    names = [fields(v) for v in first]
    columns = list(dict.fromkeys(k for n in names for k in n)) if names and all(n is not None for n in names) else []
    if not columns:
        return out(len(x), 1, ['value'], [bool(items) and all(number(v) for v in items)], index, ([v] for v in items))
    shown = columns[:width]
    rows = [[field(v, k) for k in shown] for v in items]
    numeric = [bool(rows) and all(number(r[i]) or r[i] is None or r[i] is missing for r in rows) for i in range(len(shown))]
    return out(len(x), len(columns), shown, numeric, index, rows)
