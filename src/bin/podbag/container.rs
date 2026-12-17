//! `ps`, `inspect`, `logs`, `rm`, `stop`, `kill`.

use crate::args::{ExecArgs, parse_env, parse_signal};
use crate::image::report;
use podbag::{
    ContainerHandle, ContainerInfo, Error, ErrorKind, ExecOptions, Image, LogLine, Status, Stream,
};
use std::io::Write;
use std::time::Duration;

pub fn ps(all: bool, quiet: bool) -> i32 {
    let list = match ContainerHandle::list(all) {
        Ok(l) => l,
        Err(e) => return report(&e),
    };
    if quiet {
        list.iter().for_each(|c| println!("{}", &c.id[..12]));
        return 0;
    }
    let now = podbag::state::now();
    let rows: Vec<[String; 7]> = list
        .iter()
        .map(|c| {
            [
                c.id[..12].to_string(),
                short_image(&c.image),
                command(c),
                format!(
                    "{} ago",
                    human_duration(now.saturating_sub(c.state.created))
                ),
                status(c, now),
                ports(c),
                c.name.clone(),
            ]
        })
        .collect();
    print_table(
        &[
            "CONTAINER ID",
            "IMAGE",
            "COMMAND",
            "CREATED",
            "STATUS",
            "PORTS",
            "NAMES",
        ],
        &rows,
    );
    0
}

pub fn inspect(target: &str) -> i32 {
    let json = match ContainerHandle::get(target).and_then(|h| h.info()) {
        Ok(info) => serde_json::to_string_pretty(&info),
        // Not a container: maybe an image.
        Err(e) if e.kind == ErrorKind::NotFound => match Image::get(target) {
            Ok(image) => serde_json::to_string_pretty(&image),
            Err(_) => return report(&e),
        },
        Err(e) => return report(&e),
    };
    println!("{}", json.unwrap_or_default());
    0
}

fn log_batch<'a>(lines: &'a [LogLine], tail: &mut Option<usize>) -> &'a [LogLine] {
    // Only the first read is history, even if it was empty.
    let skip = tail.take().map_or(0, |n| lines.len().saturating_sub(n));
    &lines[skip..]
}

pub fn logs(target: &str, follow: bool, mut tail: Option<usize>) -> i32 {
    let handle = match ContainerHandle::get(target) {
        Ok(h) => h,
        Err(e) => return report(&e),
    };
    let mut follower = match handle.follow_logs() {
        Ok(f) => f,
        Err(e) => return report(&e),
    };
    loop {
        // Check before reading, so output written just before the end is still read.
        let running = follow
            && handle
                .info()
                .is_ok_and(|i| i.state.status == Status::Running);
        let lines = match follower.next_lines() {
            Ok(l) => l,
            Err(e) => return report(&e),
        };
        for line in log_batch(&lines, &mut tail) {
            let _ = match line.stream {
                Stream::Stdout => std::io::stdout().write_all(line.log.as_bytes()),
                Stream::Stderr => std::io::stderr().write_all(line.log.as_bytes()),
            };
        }
        let _ = std::io::stdout().flush();
        if !running {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn rm(targets: &[String], force: bool, volumes: bool) -> i32 {
    let remove = |h: &ContainerHandle| {
        let removed = if volumes {
            h.remove_with_volumes(force)
        } else {
            h.remove(force)
        };
        removed.map(|()| println!("{}", h.id()))
    };
    if !force || targets.len() < 2 {
        return each(targets, remove);
    }
    // With several containers to end: all of them first, so that what follows each end
    // (the state, the network address, the cgroup) happens for all at the same time, not
    // for one after another.
    const SIGKILL: i32 = 9;
    let dirs = podbag::paths::dirs().ok();
    let mut lookup = ContainerHandle::lookup().ok();
    // Each container that is there now, and whether it removes itself when it ends
    // (`--rm`): only such a one may be gone before its turn comes.
    let found: Vec<Option<(ContainerHandle, bool)>> = targets
        .iter()
        .map(|t| {
            let handle = lookup.as_mut()?.get(t).ok()?;
            let removes_itself = dirs.as_ref().is_some_and(|d| {
                podbag::state::read_config(d, handle.id()).is_ok_and(|c| c.auto_remove)
            });
            Some((handle, removes_itself))
        })
        .collect();
    for (h, _) in found.iter().flatten() {
        // One that does not run says so when it is removed, below.
        let _ = h.kill(SIGKILL);
    }
    let gone = |h: &ContainerHandle| matches!(ContainerHandle::get(h.id()), Err(e) if e.kind == podbag::ErrorKind::NotFound);
    let mut code = 0;
    let mut done = std::collections::HashSet::new();
    for (t, entry) in targets.iter().zip(&found) {
        let result = match entry {
            Some((h, removes_itself)) if done.insert(h.id().to_string()) => match remove(h) {
                // It removes itself (and its anonymous volumes) now that it has ended,
                // perhaps at this very moment: when it is gone, that is what was asked
                // for. Its own removal gets a moment; then one more try.
                Err(first) if *removes_itself => {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
                    loop {
                        if gone(h) {
                            println!("{}", h.id());
                            break Ok(());
                        }
                        if std::time::Instant::now() >= deadline {
                            break remove(h).map_err(|_| first);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                removed => removed,
            },
            // Not there when the command began, or named a second time: the usual answer.
            _ => ContainerHandle::get(t).and_then(|h| remove(&h)),
        };
        if let Err(e) = result {
            code = report(&e);
        }
    }
    code
}

/// `podbag start`: in the background, or with `-a` attached to this terminal (one
/// container); `-i` connects stdin.
pub fn start(targets: &[String], attach: bool, interactive: bool) -> i32 {
    if !attach {
        return each(targets, |h| h.start().map(|()| println!("{}", h.id())));
    }
    if targets.len() != 1 {
        eprintln!("podbag: start -a takes one container");
        return 125;
    }
    let handle = match ContainerHandle::get(&targets[0]) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("podbag: {e}");
            return e.exit_code();
        }
    };
    let tty = podbag::state::read_config(
        &match podbag::paths::dirs() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("podbag: {e}");
                return e.exit_code();
            }
        },
        handle.id(),
    )
    .map(|s| s.tty)
    .unwrap_or(false);
    use podbag::helper::Io;
    let result = crate::run::foreground(tty && interactive, |_| {
        let stdin = if interactive { Io::Inherit } else { Io::Null };
        handle.start_attached(stdin, Io::Inherit, Io::Inherit)
    });
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("podbag: {e}");
            e.exit_code()
        }
    }
}

/// `podbag restart`.
pub fn restart(targets: &[String], seconds: Option<i64>) -> i32 {
    each(targets, |h| {
        h.restart_configured(seconds)
            .map(|()| println!("{}", h.id()))
    })
}

pub fn stop(targets: &[String], seconds: Option<i64>) -> i32 {
    each(targets, |h| {
        h.stop_configured(seconds).map(|_| println!("{}", h.id()))
    })
}

pub fn kill(targets: &[String], signal: &str) -> i32 {
    let Some(sig) = parse_signal(signal) else {
        return report(&Error::new(
            ErrorKind::InvalidInput,
            format!("invalid signal {signal}"),
            "use a name like TERM or KILL, or a number",
            "run `kill -l` for the list",
        ));
    };
    each(targets, |h| h.kill(sig).map(|()| println!("{}", h.id())))
}

pub fn exec(a: ExecArgs) -> i32 {
    let (target, command) = a
        .args
        .split_first()
        .expect("clap requires a container and a command");
    let options = ExecOptions {
        env: a
            .env
            .iter()
            .filter_map(|e| parse_env(e, |k| std::env::var(k).ok()))
            .collect(),
        workdir: a.workdir,
        user: a.user,
        tty: a.tty,
        interactive: a.interactive,
        size: None,
    };
    let forwarded = [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGHUP];
    podbag::signals::block(&forwarded);
    let result = ContainerHandle::get(target).and_then(|h| {
        let _raw = (a.tty && a.interactive)
            .then(crate::run::raw_terminal)
            .flatten();
        let running = h.exec_inherit(command, &options)?;
        running.forward_signals(&forwarded);
        running.wait()
    });
    match result {
        Ok(code) => code,
        Err(e) => {
            podbag::signals::ignore(&forwarded);
            report(&e)
        }
    }
}

/// Apply `f` to each container; report errors and keep going, like Docker.
fn each(targets: &[String], f: impl Fn(&ContainerHandle) -> podbag::Result<()>) -> i32 {
    let mut code = 0;
    // One look at the container list for all of them.
    let mut lookup = ContainerHandle::lookup().ok();
    for t in targets {
        let handle = match &mut lookup {
            Some(lookup) => lookup.get(t),
            None => ContainerHandle::get(t),
        };
        if let Err(e) = handle.and_then(|h| f(&h)) {
            code = report(&e);
        }
    }
    code
}

fn short_image(image: &str) -> String {
    image
        .strip_prefix("docker.io/library/")
        .or_else(|| image.strip_prefix("docker.io/"))
        .unwrap_or(image)
        .to_string()
}

fn command(c: &ContainerInfo) -> String {
    let full = c.command.join(" ");
    let short: String = full.chars().take(20).collect();
    if full.chars().count() > 20 {
        format!("\"{short}…\"")
    } else {
        format!("\"{full}\"")
    }
}

/// Docker's PORTS column: `0.0.0.0:8080->80/tcp`, while the container runs.
fn ports(c: &ContainerInfo) -> String {
    if c.state.status != Status::Running {
        return String::new();
    }
    c.state
        .ports
        .iter()
        .map(|p| {
            let proto = match p.proto {
                podbag::network::Proto::Tcp => "tcp",
                podbag::network::Proto::Udp => "udp",
            };
            format!(
                "{}:{}->{}/{proto}",
                p.host_ip, p.host_port, p.container_port
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn status(c: &ContainerInfo, now: u64) -> String {
    match c.state.status {
        Status::Created => "Created".to_string(),
        Status::Running => format!(
            "Up {}{}",
            human_duration(now.saturating_sub(c.state.started.unwrap_or(now))),
            if c.state.paused {
                " (Paused)"
            } else {
                c.health.as_ref().map_or("", |h| h.status.ps_suffix())
            }
        ),
        Status::Exited => {
            let code = c.state.exit_code.map_or("?".to_string(), |c| c.to_string());
            let ago = human_duration(now.saturating_sub(c.state.finished.unwrap_or(now)));
            match c.state.oom {
                Some(reason) => format!("Exited ({code}, out of memory: {reason}) {ago} ago"),
                None => format!("Exited ({code}) {ago} ago"),
            }
        }
    }
}

/// Docker's wording for a duration in seconds.
fn human_duration(secs: u64) -> String {
    match secs {
        0 => "Less than a second".to_string(),
        1 => "1 second".to_string(),
        2..60 => format!("{secs} seconds"),
        60..120 => "About a minute".to_string(),
        120..3600 => format!("{} minutes", secs / 60),
        3600..7200 => "About an hour".to_string(),
        7200..172_800 => format!("{} hours", secs / 3600),
        _ => format!("{} days", secs / 86_400),
    }
}

/// The container tables: cells separated by three spaces.
pub(crate) fn print_table<const N: usize>(header: &[&str; N], rows: &[[String; N]]) {
    crate::table::print_table(header, rows, "   ");
}

#[cfg(test)]
mod tests {
    use super::*;
    use podbag::LogFollower;
    use podbag::shim::logbook::{LOG_FILE_LIMIT, LogWriter};

    #[test]
    fn tail_limits_only_the_saved_log_lines() -> Result<(), Box<dyn std::error::Error>> {
        for (mut tail, expected) in [
            (None, "one\ntwo\nthree\n"),
            (Some(5), "one\ntwo\nthree\n"),
            (Some(2), "two\nthree\n"),
            (Some(0), ""),
        ] {
            let tmp = tempfile::tempdir()?;
            let mut writer = LogWriter::open(tmp.path(), LOG_FILE_LIMIT)?;
            writer.write(Stream::Stdout, b"one\n")?;
            writer.write(Stream::Stderr, b"two\n")?;
            writer.write(Stream::Stdout, b"three\n")?;
            let mut follower = LogFollower::new(tmp.path());
            let mut read = || -> podbag::Result<String> {
                Ok(log_batch(&follower.next_lines()?, &mut tail)
                    .iter()
                    .map(|line| line.log.as_str())
                    .collect())
            };
            assert_eq!(read()?, expected);
            writer.write(Stream::Stdout, b"four\n")?;
            assert_eq!(read()?, "four\n");
            assert_eq!(read()?, "");
        }
        Ok(())
    }

    #[test]
    fn tail_does_not_replay_history_during_rotation() -> Result<(), Box<dyn std::error::Error>> {
        for (mut tail, expected) in [(Some(0), ""), (Some(1), "two\n")] {
            let tmp = tempfile::tempdir()?;
            let mut writer = LogWriter::open(tmp.path(), LOG_FILE_LIMIT)?;
            writer.write(Stream::Stdout, b"one\n")?;
            writer.write(Stream::Stderr, b"two\n")?;
            drop(writer);
            // Poll between the writer's rename and the creation of the new log.
            std::fs::rename(tmp.path().join("log.json"), tmp.path().join("log.json.1"))?;

            let mut follower = LogFollower::new(tmp.path());
            let mut read = || -> podbag::Result<String> {
                Ok(log_batch(&follower.next_lines()?, &mut tail)
                    .iter()
                    .map(|line| line.log.as_str())
                    .collect())
            };
            assert_eq!(read()?, expected);
            assert_eq!(read()?, "");

            let mut writer = LogWriter::open(tmp.path(), LOG_FILE_LIMIT)?;
            writer.write(Stream::Stdout, b"three\n")?;
            assert_eq!(read()?, "three\n");
            assert_eq!(read()?, "");
        }
        Ok(())
    }
}
