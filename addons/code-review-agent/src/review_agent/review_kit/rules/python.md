---
paths: *.py
---
- Mutable default arguments, class attributes and module globals that end up
  shared; closures that see the last value of a loop variable.
- `None`, an empty list or a missing key reaching code that assumes a value,
  when the source can really give it.
- Bare or too broad `except` that hides a failure, a cause lost without
  `raise ... from`, and `assert` used to validate input.
- Files, sockets, locks and processes not closed on every path;
  `subprocess` without a timeout or with its exit code ignored.
- Blocking calls inside `async def`; tasks that are created and never awaited
  or kept, so that errors vanish; check-then-act on shared state.
- `eval`, `pickle`, `yaml.load`, `shell=True` and SQL built from strings with
  outside input; paths joined without a check that they stay inside.
- Naive and aware datetimes mixed; `is` used to compare values.
- Not a finding: style, or an edge case the callers already rule out.
