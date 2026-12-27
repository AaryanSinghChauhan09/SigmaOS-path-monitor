//! Integration tests for sigmaos-path-monitor CLI.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "pathmon-cli-{}-{}-{}",
        std::process::id(),
        tag,
        N.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&d).unwrap();
    d
}

fn run(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sigmaos-path-monitor"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn snapshot_lists_tree() {
    let d = tmpdir("snap");
    fs::write(d.join("a.txt"), b"12345").unwrap();
    fs::create_dir(d.join("sub")).unwrap();
    let (ok, out, _) = run(&["snapshot", d.to_str().unwrap()]);
    assert!(ok);
    assert!(out.contains("a.txt"));
    assert!(out.contains("File"));
    fs::remove_dir_all(&d).ok();
}

#[test]
fn once_detects_created_file() {
    let d = tmpdir("once");
    // Spawn a writer that creates a file mid-window.
    let d2 = d.clone();
    let h = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        fs::write(d2.join("late.txt"), b"x").unwrap();
    });
    let (ok, out, _) = run(&["once", d.to_str().unwrap(), "--delay", "600"]);
    h.join().unwrap();
    assert!(ok);
    assert!(out.contains("CREATED"), "output: {out}");
    assert!(out.contains("late.txt"));
    fs::remove_dir_all(&d).ok();
}

#[test]
fn once_json_output() {
    let d = tmpdir("json");
    let d2 = d.clone();
    let h = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        fs::write(d2.join("j.txt"), b"x").unwrap();
    });
    let (ok, out, _) = run(&["once", d.to_str().unwrap(), "--delay", "500", "--json"]);
    h.join().unwrap();
    assert!(ok);
    assert!(out.contains("\"event\":\"created\""), "output: {out}");
    fs::remove_dir_all(&d).ok();
}

#[test]
fn missing_path_errors() {
    let (ok, _, err) = run(&["snapshot", "/nonexistent/definitely-not-here"]);
    assert!(!ok);
    assert!(err.contains("does not exist"));
}

#[test]
fn no_recursive_skips_children() {
    let d = tmpdir("norec");
    fs::create_dir(d.join("sub")).unwrap();
    fs::write(d.join("sub/inner.txt"), b"x").unwrap();
    let (ok, out, _) = run(&["snapshot", d.to_str().unwrap(), "-n"]);
    assert!(ok);
    assert!(!out.contains("inner.txt"), "output: {out}");
    fs::remove_dir_all(&d).ok();
}

#[test]
fn exclude_filters() {
    let d = tmpdir("excl");
    fs::write(d.join("skip.tmp"), b"x").unwrap();
    fs::write(d.join("keep.txt"), b"x").unwrap();
    let (ok, out, _) = run(&["snapshot", d.to_str().unwrap(), "--exclude", ".tmp"]);
    assert!(ok);
    assert!(!out.contains("skip.tmp"));
    assert!(out.contains("keep.txt"));
    fs::remove_dir_all(&d).ok();
}

#[test]
fn watch_once_stops_after_event() {
    let d = tmpdir("wonce");
    let d2 = d.clone();
    let h = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        fs::write(d2.join("trigger.txt"), b"x").unwrap();
    });
    let out = Command::new(env!("CARGO_BIN_EXE_sigmaos-path-monitor"))
        .args(["watch", d.to_str().unwrap(), "--once", "-i", "100"])
        .output()
        .unwrap();
    h.join().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("CREATED"), "stdout: {s}");
    fs::remove_dir_all(&d).ok();
}
