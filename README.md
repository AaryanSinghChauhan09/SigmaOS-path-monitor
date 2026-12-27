# SigmaOS-path-monitor

Filesystem change monitor for SigmaOS — polling-based watcher inspired
by `inotifywait`/`fswatch`, dependency-free.

## Features

- **Snapshot/diff engine**: captures `(size, mtime, kind)` per path and
  diffs consecutive snapshots
- **Four event types**: `CREATED`, `MODIFIED`, `DELETED`, `TYPECHANGED`
  (e.g. file → directory)
- **Symlink-safe**: `symlink_metadata` throughout; links recorded but
  never followed
- **Filters**: `--no-recursive`, `--skip-hidden`, repeatable
  `--exclude SUBSTR`
- **Output**: human-readable lines or JSON Lines (`--json`)
- **Sub-second polling**: configurable `--interval` (default 500 ms)

## Usage

```sh
# Continuous watch (Ctrl-C to stop)
sigmaos-path-monitor watch ~/Downloads -i 250

# One-shot diff after a delay — script-friendly
sigmaos-path-monitor once /var/log --delay 5000 --json

# Stop after the first event batch
sigmaos-path-monitor watch . --once

# Dump current tree state
sigmaos-path-monitor snapshot /etc --skip-hidden --exclude cache
```

## Commands

| Command | Description |
|---------|-------------|
| `watch <PATH>` | Poll and emit events until killed or `--once` fires |
| `once <PATH>` | Two scans `--delay` ms apart, print the diff |
| `snapshot <PATH>` | Print `kind ⇥ size ⇥ path` for every entry |

## Known limitations

- **Polling, not inotify**: minimum latency ≈ poll interval; CPU cost
  scales with tree size × frequency. Fine for dirs/scripts; for
  kernel-event precision use `inotifywait`.
- No rename detection (delete+create pair instead)
- No glob/include filters, only substring excludes
- Whole-tree rescan each poll — very large trees want longer intervals

## Development

```sh
cargo build && cargo test
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --check
```

MSRV: Rust 1.75. `#![forbid(unsafe_code)]`.
