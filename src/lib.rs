//! path-monitor — filesystem change monitor for SigmaOS.
//!
//! Polling-based watcher (inotify-free, works on any filesystem):
//! builds a snapshot tree of `(size, mtime, kind)` per path, diffs
//! consecutive snapshots, and reports Created / Modified / Deleted
//! events. Symlinks are recorded but never followed.
//!
//! Inspired by `inotifywait`/`fswatch` but dependency-free: polling
//! interval is configurable, events are deduplicated per scan, and
//! output is line- or JSON-oriented for scripting.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// What kind of filesystem object an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Regular file.
    File,
    /// Directory.
    Dir,
    /// Symbolic link (target never followed).
    Symlink,
    /// Other (fifo, socket, device…).
    Other,
}

/// Per-path state captured in a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// File size in bytes (0 for dirs/symlinks).
    pub size: u64,
    /// Modification time.
    pub mtime: SystemTime,
    /// Entry kind.
    pub kind: Kind,
}

/// A point-in-time view of a path tree: absolute path → Entry.
///
/// For a file watch the map has one entry; for a directory watch it
/// contains every descendant (when `recursive`).
pub type Snapshot = BTreeMap<PathBuf, Entry>;

/// One detected change between two snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Path appeared.
    Created(PathBuf),
    /// Path content/metadata changed (size or mtime differs).
    Modified(PathBuf),
    /// Path disappeared.
    Deleted(PathBuf),
    /// Kind changed (e.g. file → dir, file → symlink).
    TypeChanged(PathBuf, Kind, Kind),
}

impl Event {
    /// Stable event-type name for output.
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Created(_) => "created",
            Self::Modified(_) => "modified",
            Self::Deleted(_) => "deleted",
            Self::TypeChanged(..) => "typechanged",
        }
    }

    /// The affected path.
    pub fn path(&self) -> &Path {
        match self {
            Self::Created(p)
            | Self::Modified(p)
            | Self::Deleted(p)
            | Self::TypeChanged(p, _, _) => p,
        }
    }
}

/// Options controlling snapshot construction.
#[derive(Debug, Clone)]
pub struct WatchOpts {
    /// Recurse into subdirectories.
    pub recursive: bool,
    /// Skip hidden entries (names starting with `.`).
    pub skip_hidden: bool,
    /// Substrings; any path containing one is excluded.
    pub excludes: Vec<String>,
}

impl Default for WatchOpts {
    fn default() -> Self {
        Self {
            recursive: true,
            skip_hidden: false,
            excludes: Vec::new(),
        }
    }
}

fn excluded(path: &Path, opts: &WatchOpts) -> bool {
    let s = path.to_string_lossy();
    opts.excludes.iter().any(|e| s.contains(e.as_str()))
}

fn entry_from_meta(md: &fs::Metadata) -> Entry {
    let ft = md.file_type();
    let kind = if ft.is_symlink() {
        Kind::Symlink
    } else if ft.is_dir() {
        Kind::Dir
    } else if ft.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    Entry {
        size: if kind == Kind::File { md.len() } else { 0 },
        mtime: md.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        kind,
    }
}

/// Build a snapshot of `root` (file or directory).
///
/// Uses `symlink_metadata` throughout — symlinks are recorded as
/// `Kind::Symlink` and never traversed. Unreadable entries are skipped
/// rather than failing the whole scan.
pub fn snapshot(root: &Path, opts: &WatchOpts) -> io::Result<Snapshot> {
    let mut map = BTreeMap::new();
    let md = fs::symlink_metadata(root)?;
    let root_entry = entry_from_meta(&md);
    map.insert(root.to_path_buf(), root_entry.clone());

    if root_entry.kind != Kind::Dir {
        return Ok(map);
    }

    // `recursive=false` scans exactly one level: children are recorded
    // but their subtrees are never descended into.
    let mut stack = vec![(root.to_path_buf(), opts.recursive)];
    while let Some((dir, descend)) = stack.pop() {
        let rd = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for item in rd.flatten() {
            let p = item.path();
            if opts.skip_hidden
                && p.file_name()
                    .map(|n| n.to_string_lossy().starts_with('.'))
                    .unwrap_or(false)
            {
                continue;
            }
            if excluded(&p, opts) {
                continue;
            }
            let Ok(md) = fs::symlink_metadata(&p) else {
                continue;
            };
            let e = entry_from_meta(&md);
            let is_dir = e.kind == Kind::Dir;
            map.insert(p.clone(), e);
            if is_dir && descend {
                stack.push((p, true));
            }
        }
    }
    Ok(map)
}

/// Diff two snapshots into a sorted event list (path order).
pub fn diff(old: &Snapshot, new: &Snapshot) -> Vec<Event> {
    let mut events = Vec::new();
    for (p, ne) in new {
        match old.get(p) {
            None => events.push(Event::Created(p.clone())),
            Some(oe) if oe.kind != ne.kind => {
                events.push(Event::TypeChanged(p.clone(), oe.kind, ne.kind));
            }
            Some(oe) if oe.size != ne.size || oe.mtime != ne.mtime => {
                events.push(Event::Modified(p.clone()));
            }
            _ => {}
        }
    }
    for p in old.keys() {
        if !new.contains_key(p) {
            events.push(Event::Deleted(p.clone()));
        }
    }
    events.sort_by(|a, b| a.path().cmp(b.path()));
    events
}

/// Poll `root` every `interval`, invoking `on_event` for each diff.
///
/// Returns when `should_stop` yields true (checked each cycle) or on
/// I/O error of the root path. `on_event` receives events in batches.
pub fn watch<F, S>(
    root: &Path,
    opts: &WatchOpts,
    interval: Duration,
    mut on_event: F,
    mut should_stop: S,
) -> io::Result<()>
where
    F: FnMut(&[Event]),
    S: FnMut() -> bool,
{
    let mut prev = snapshot(root, opts)?;
    loop {
        std::thread::sleep(interval);
        if should_stop() {
            return Ok(());
        }
        let cur = match snapshot(root, opts) {
            Ok(s) => s,
            Err(_) => continue, // root temporarily unavailable
        };
        let events = diff(&prev, &cur);
        prev = cur;
        if !events.is_empty() {
            on_event(&events);
        }
    }
}

/// Serialize events as JSON Lines (one object per line).
pub fn events_jsonl(events: &[Event]) -> String {
    let mut out = String::new();
    for e in events {
        let path = json_str(&e.path().display().to_string());
        match e {
            Event::Created(_) => {
                out.push_str(&format!("{{\"event\":\"created\",\"path\":{path}}}\n"))
            }
            Event::Modified(_) => {
                out.push_str(&format!("{{\"event\":\"modified\",\"path\":{path}}}\n"))
            }
            Event::Deleted(_) => {
                out.push_str(&format!("{{\"event\":\"deleted\",\"path\":{path}}}\n"))
            }
            Event::TypeChanged(_, a, b) => out.push_str(&format!(
                "{{\"event\":\"typechanged\",\"path\":{path},\"from\":\"{}\",\"to\":\"{}\"}}\n",
                kind_name(*a),
                kind_name(*b)
            )),
        }
    }
    out
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::File => "file",
        Kind::Dir => "dir",
        Kind::Symlink => "symlink",
        Kind::Other => "other",
    }
}

/// Human-readable single-line event.
pub fn format_event(e: &Event) -> String {
    match e {
        Event::Created(p) => format!("CREATED {}", p.display()),
        Event::Modified(p) => format!("MODIFIED {}", p.display()),
        Event::Deleted(p) => format!("DELETED {}", p.display()),
        Event::TypeChanged(p, a, b) => format!(
            "TYPECHANGED {} ({} -> {})",
            p.display(),
            kind_name(*a),
            kind_name(*b)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static N: AtomicUsize = AtomicUsize::new(0);

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "pathmon-test-{}-{}-{}",
            std::process::id(),
            tag,
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn snapshot_captures_tree() {
        let d = tmpdir("snap");
        fs::write(d.join("a.txt"), b"hello").unwrap();
        fs::create_dir(d.join("sub")).unwrap();
        fs::write(d.join("sub/b.txt"), b"world!").unwrap();

        let opts = WatchOpts::default();
        let s = snapshot(&d, &opts).unwrap();
        // root + a.txt + sub + sub/b.txt = 4
        assert_eq!(s.len(), 4);
        assert_eq!(s[&d.join("a.txt")].size, 5);
        assert_eq!(s[&d.join("sub")].kind, Kind::Dir);
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn snapshot_non_recursive() {
        let d = tmpdir("norec");
        fs::create_dir(d.join("sub")).unwrap();
        fs::write(d.join("sub/b.txt"), b"x").unwrap();
        let opts = WatchOpts {
            recursive: false,
            ..Default::default()
        };
        let s = snapshot(&d, &opts).unwrap();
        assert_eq!(s.len(), 2); // root + sub
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn diff_detects_all_event_kinds() {
        let d = tmpdir("diff");
        fs::write(d.join("keep.txt"), b"same").unwrap();
        fs::write(d.join("mod.txt"), b"v1").unwrap();
        fs::write(d.join("del.txt"), b"gone").unwrap();
        let opts = WatchOpts::default();
        let old = snapshot(&d, &opts).unwrap();

        fs::write(d.join("mod.txt"), b"v2-longer").unwrap();
        fs::remove_file(d.join("del.txt")).unwrap();
        fs::write(d.join("new.txt"), b"new").unwrap();
        fs::remove_file(d.join("keep.txt")).unwrap();
        fs::create_dir(d.join("keep.txt")).unwrap(); // type change

        let new = snapshot(&d, &opts).unwrap();
        let ev = diff(&old, &new);
        let kinds: Vec<&str> = ev.iter().map(|e| e.kind_str()).collect();
        assert!(kinds.contains(&"created"));
        assert!(kinds.contains(&"modified"));
        assert!(kinds.contains(&"deleted"));
        assert!(kinds.contains(&"typechanged"));
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn symlink_not_followed() {
        let d = tmpdir("sym");
        fs::write(d.join("target.txt"), b"data").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(d.join("target.txt"), d.join("link")).unwrap();
        let s = snapshot(&d, &WatchOpts::default()).unwrap();
        assert_eq!(s[&d.join("link")].kind, Kind::Symlink);
        assert_eq!(s.len(), 3); // root, target, link — no target's children dup
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn excludes_and_hidden() {
        let d = tmpdir("excl");
        fs::write(d.join(".hidden"), b"h").unwrap();
        fs::write(d.join("skipme.tmp"), b"s").unwrap();
        fs::write(d.join("keep.txt"), b"k").unwrap();
        let opts = WatchOpts {
            skip_hidden: true,
            excludes: vec![".tmp".into()],
            ..Default::default()
        };
        let s = snapshot(&d, &opts).unwrap();
        assert_eq!(s.len(), 2); // root + keep.txt
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn watch_emits_events() {
        let d = tmpdir("watch");
        let opts = WatchOpts::default();
        let d2 = d.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            fs::write(d2.join("appeared.txt"), b"x").unwrap();
        });
        let mut got = Vec::new();
        let mut ticks = 0;
        watch(
            &d,
            &opts,
            Duration::from_millis(20),
            |ev| got.extend(ev.iter().cloned()),
            || {
                ticks += 1;
                ticks > 8
            },
        )
        .unwrap();
        handle.join().unwrap();
        assert!(got
            .iter()
            .any(|e| e.kind_str() == "created" && e.path().ends_with("appeared.txt")));
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn jsonl_and_format() {
        let d = PathBuf::from("/tmp/x");
        let evs = vec![
            Event::Created(d.join("a")),
            Event::Deleted(d.join("b")),
            Event::TypeChanged(d.join("c"), Kind::File, Kind::Dir),
        ];
        let j = events_jsonl(&evs);
        assert_eq!(j.lines().count(), 3);
        assert!(j.contains("\"event\":\"created\""));
        assert!(format_event(&evs[0]).starts_with("CREATED"));
    }
}
