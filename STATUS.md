# STATUS — SigmaOS-path-monitor

**Maturity:** Beta
**Language:** Rust (zero external dependencies)

## Implemented

- `snapshot(root, WatchOpts)` — iterative tree walk, symlink-safe,
  permission-tolerant; `recursive` flag gives depth-1 vs full depth
- `diff(old, new)` — pure snapshot comparison → sorted `Event` list
  (Created/Modified/Deleted/TypeChanged); mtime+size based
- `watch(root, opts, interval, on_event, should_stop)` — polling loop
  with injectable stop predicate (testable, embeddable)
- `events_jsonl` / `format_event` — JSONL + human output
- CLI: `watch` / `once` / `snapshot`; `-i/--interval`, `--delay`,
  `--once`, `--json`, `-n/--no-recursive`, `--skip-hidden`,
  `--exclude` (repeatable)
- 14 tests (7 unit + 7 CLI integration incl. timed watch/once cases),
  clippy `-D warnings` clean, fmt clean
- Live-verified: `watch --once` emitted `CREATED` + dir `MODIFIED`
  correctly

## Known limitations

- Polling-based (no inotify/kqueue) — latency ≥ interval
- No rename correlation, no include-globs, no rate limiting/debounce
- `watch --once` with zero events runs until killed (documented)
- Metadata-only diff: content changes that preserve size+mtime are
  invisible (same as most polling watchers)

## Test evidence

`cargo test` — 14 passed. Integration tests cover snapshot listing,
once-diff created-file detection, JSONL output, missing path, non-
recursive scan, excludes, and `watch --once` lifecycle.

## Next milestones

- Optional inotify backend where available (mechanism/policy split)
- Rename heuristics (size+mtime+inode matching)
- Include glob filters, event rate limiting
