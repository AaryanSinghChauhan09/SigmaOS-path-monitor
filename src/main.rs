#![forbid(unsafe_code)]

//! sigmaos-path-monitor — filesystem change monitor CLI.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use sigmaos_path_monitor_lib as pm;

fn usage() -> &'static str {
    "sigmaos-path-monitor — filesystem change monitor\n\
     \n\
     USAGE:\n  \
       sigmaos-path-monitor watch <PATH> [OPTIONS]\n  \
       sigmaos-path-monitor once <PATH> [OPTIONS]   (two scans, one diff)\n  \
       sigmaos-path-monitor snapshot <PATH> [OPTIONS]\n\
     OPTIONS:\n  \
       -i, --interval MS    poll interval in milliseconds (default 500)\n  \
           --once           for `watch`: stop after first event batch\n  \
           --delay MS       for `once`: delay between scans (default 1000)\n  \
       -n, --no-recursive   don't descend into subdirectories\n  \
           --skip-hidden    ignore dotfiles/dot-directories\n  \
           --exclude STR    exclude paths containing STR (repeatable)\n  \
           --json           emit JSON Lines instead of text\n  \
       -h, --help           this help\n\
     `watch` runs until killed (SIGINT/SIGTERM). Events:\n  \
     CREATED / MODIFIED / DELETED / TYPECHANGED <path>\n"
}

struct Args {
    cmd: String,
    path: PathBuf,
    interval_ms: u64,
    delay_ms: u64,
    once: bool,
    json: bool,
    opts: pm::WatchOpts,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let cmd = it
        .next()
        .ok_or_else(|| format!("missing command\n{}", usage()))?;
    if cmd == "-h" || cmd == "--help" {
        print!("{}", usage());
        std::process::exit(0);
    }
    let path = it
        .next()
        .ok_or_else(|| format!("missing PATH\n{}", usage()))?;

    let mut a = Args {
        cmd,
        path: PathBuf::from(path),
        interval_ms: 500,
        delay_ms: 1000,
        once: false,
        json: false,
        opts: pm::WatchOpts::default(),
    };
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{}", usage());
                std::process::exit(0);
            }
            "-i" | "--interval" => {
                a.interval_ms = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--interval needs a millisecond value")?;
            }
            "--delay" => {
                a.delay_ms = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--delay needs a millisecond value")?;
            }
            "--once" => a.once = true,
            "--json" => a.json = true,
            "-n" | "--no-recursive" => a.opts.recursive = false,
            "--skip-hidden" => a.opts.skip_hidden = true,
            "--exclude" => {
                let v = it.next().ok_or("--exclude needs a value")?;
                a.opts.excludes.push(v);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    if a.interval_ms == 0 {
        return Err("--interval must be > 0".into());
    }
    Ok(a)
}

fn emit(events: &[pm::Event], json: bool) {
    if json {
        print!("{}", pm::events_jsonl(events));
    } else {
        for e in events {
            println!("{}", pm::format_event(e));
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let a = parse_args()?;
    if !a.path.exists() {
        return Err(format!("path does not exist: {}", a.path.display()));
    }

    match a.cmd.as_str() {
        "snapshot" => {
            let s = pm::snapshot(&a.path, &a.opts).map_err(|e| e.to_string())?;
            for (p, e) in &s {
                println!("{:?}\t{}\t{}", e.kind, e.size, p.display());
            }
        }
        "once" => {
            let first = pm::snapshot(&a.path, &a.opts).map_err(|e| e.to_string())?;
            std::thread::sleep(Duration::from_millis(a.delay_ms));
            let second = pm::snapshot(&a.path, &a.opts).map_err(|e| e.to_string())?;
            emit(&pm::diff(&first, &second), a.json);
        }
        "watch" => {
            use std::sync::atomic::{AtomicBool, Ordering};
            use std::sync::Arc;
            let json = a.json;
            let once = a.once;
            let done = Arc::new(AtomicBool::new(false));
            let done2 = done.clone();
            let interval = Duration::from_millis(a.interval_ms);
            pm::watch(
                &a.path,
                &a.opts,
                interval,
                move |ev| {
                    emit(ev, json);
                    if once {
                        done2.store(true, Ordering::Relaxed);
                    }
                },
                move || done.load(Ordering::Relaxed),
            )
            .map_err(|e| e.to_string())?;
        }
        other => return Err(format!("unknown command: {other}\n{}", usage())),
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("sigmaos-path-monitor: {e}");
            ExitCode::from(2)
        }
    }
}
