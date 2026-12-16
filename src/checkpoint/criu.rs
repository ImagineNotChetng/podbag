//! A client for `criu swrk`: CRIU as a child process that takes RPC requests (CRIU's
//! `rpc.proto` messages) over a socket pair, as runc and libcriu use it.

use super::rpc::{CriuReq, CriuReqType, CriuResp};
use crate::linux::Parent;
use crate::{Error, ErrorKind, Result};
use prost::Message;
use std::ffi::CString;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};

/// The largest message CRIU sends (its own receive buffer is the same size).
const MAX_MESSAGE: usize = 40960;

/// Make CRIU's log file `path` (in its work folder) before CRIU runs, with the container's
/// SELinux file `label`. CRIU hands its log to code that runs as the container's processes
/// (a dump's parasite; a restore's restorer, after the label switch), and SELinux lets them
/// write only to files of their own label. CRIU truncates the file and keeps its label.
/// Nothing to do without a label (SELinux off).
pub fn labelled_log(path: &Path, label: Option<&str>) -> Result<()> {
    let Some(label) = label else {
        return Ok(());
    };
    std::fs::File::create(path).map_err(|e| {
        Error::io(
            format!("cannot make {}", path.display()),
            &e,
            "check the free disk space",
        )
    })?;
    crate::linux::lsm::label_file(path, label)
}

/// Where the CRIU binary is: `PODBAG_CRIU`, then `criu` in `PATH`, then the usual places.
pub fn binary() -> Result<PathBuf> {
    let env = std::env::var("PODBAG_CRIU").ok();
    let path = std::env::var("PATH").ok();
    find_binary(env.as_deref(), path.as_deref(), &|p: &Path| p.is_file()).ok_or_else(|| {
        Error::new(
            ErrorKind::MissingRequirement,
            "cannot find CRIU",
            "no `criu` in PATH, /usr/sbin or /usr/local/sbin",
            "install criu 4 (`apt install criu`), or set PODBAG_CRIU to its path",
        )
    })
}

fn find_binary(
    env: Option<&str>,
    path: Option<&str>,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(set) = env.filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(set));
    }
    path.into_iter()
        .flat_map(|p| p.split(':'))
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join("criu"))
        .chain(["/usr/sbin/criu", "/usr/local/sbin/criu"].map(PathBuf::from))
        .find(|p| exists(p))
}

/// Maximum tail bytes read from a CRIU log for timeout diagnostics, keeping RSS
/// and CPU bounded even when a debug dump log grows to many megabytes.
const MAX_LOG_EXCERPT_BYTES: u64 = 64 * 1024;

fn log_errors_with_end(log: &str) -> (String, Option<usize>) {
    let mut context = std::collections::VecDeque::with_capacity(6);
    let mut out = Vec::with_capacity(20);
    let mut last_idx = None;
    for (idx, line) in log.lines().enumerate() {
        if line.contains("Error") {
            while let Some((prev_idx, prev)) = context.pop_front() {
                if out.len() == 20 {
                    return (out.join("\n"), last_idx);
                }
                out.push(prev);
                last_idx = Some(prev_idx);
            }
            if out.len() == 20 {
                return (out.join("\n"), last_idx);
            }
            out.push(line);
            last_idx = Some(idx);
            if out.len() == 20 {
                return (out.join("\n"), last_idx);
            }
        } else {
            if context.len() == 5 {
                context.pop_front();
            }
            context.push_back((idx, line));
        }
    }
    (out.join("\n"), last_idx)
}

/// The lines of a CRIU log that explain a failure: each line with `Error` and up to five
/// lines before it, at most 20 lines (as runc's `logCriuErrors`).
pub fn log_errors(log: &str) -> String {
    log_errors_with_end(log).0
}

/// The part of a CRIU log worth reporting when a dump is stopped for running out of
/// time: its error lines followed by the last 20 lines when the log continues past them
/// (so an early recoverable error does not hide where CRIU stalled), or the last 20
/// lines when CRIU logged no error.
pub fn log_excerpt(log: &str) -> String {
    let (errors, last_err_idx) = log_errors_with_end(log);
    let mut tail = std::collections::VecDeque::with_capacity(20);
    for (idx, line) in log.lines().enumerate() {
        if tail.len() == 20 {
            tail.pop_front();
        }
        tail.push_back((idx, line));
    }
    let Some(last_err_idx) = last_err_idx else {
        return tail
            .into_iter()
            .map(|(_, line)| line)
            .collect::<Vec<_>>()
            .join("\n");
    };
    let tail_after: Vec<(usize, &str)> = tail
        .into_iter()
        .filter(|(idx, _)| *idx > last_err_idx)
        .collect();
    let Some(&(first_tail_idx, _)) = tail_after.first() else {
        return errors;
    };
    let tail_text = tail_after
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    if first_tail_idx > last_err_idx + 1 {
        format!("{errors}\n...\n{tail_text}")
    } else {
        format!("{errors}\n{tail_text}")
    }
}

/// Read at most the last [`MAX_LOG_EXCERPT_BYTES`] of a CRIU log file and extract
/// an excerpt for failure diagnostics. Returns `Err` when the file cannot be opened
/// or read so callers can distinguish an unreadable log from an empty one.
pub fn read_log_excerpt(path: &Path) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let truncated = len > MAX_LOG_EXCERPT_BYTES;
    let mut starts_mid_line = false;
    let window_bytes: Vec<u8> = if truncated {
        // Seek one byte earlier than the tail window so we know whether the window
        // begins at a line boundary (preceded by `\n`) or in the middle of a line.
        let seek_back = MAX_LOG_EXCERPT_BYTES + 1;
        file.seek(SeekFrom::End(-(seek_back as i64)))?;
        let mut buf = Vec::with_capacity(seek_back as usize);
        file.take(seek_back).read_to_end(&mut buf)?;
        if let Some((&prev, rest)) = buf.split_first() {
            starts_mid_line = prev != b'\n';
            rest.to_vec()
        } else {
            buf
        }
    } else {
        let mut buf = Vec::with_capacity(len as usize);
        file.take(MAX_LOG_EXCERPT_BYTES).read_to_end(&mut buf)?;
        buf
    };
    let text = String::from_utf8_lossy(&window_bytes);
    let slice = if starts_mid_line {
        // Drop the partial first line unless doing so would leave nothing in a
        // nonempty tail window (for example a single line longer than the window).
        match text.split_once('\n') {
            Some((_, rest)) if !rest.is_empty() => rest,
            _ => text.as_ref(),
        }
    } else {
        text.as_ref()
    };
    Ok(log_excerpt(slice))
}

/// How to start `criu swrk`.
pub struct Spawn<'a> {
    /// Whose child CRIU is: ours, or our parent's (`CLONE_PARENT`, for a restored process
    /// that the keeper must reap).
    pub parent: Parent,
    /// The cgroup CRIU starts in (`CLONE_INTO_CGROUP`).
    pub cgroup: Option<BorrowedFd<'a>>,
    /// Descriptors placed at these numbers (4 and up) in CRIU, for `inherit_fd`.
    pub inherit: Vec<(i32, BorrowedFd<'a>)>,
}

/// What an error says when CRIU, or a checkpoint, took longer than allowed.
pub const TOO_SLOW: &str = "the checkpoint did not finish in time";

/// A running `criu swrk`.
pub struct Swrk {
    socket: OwnedFd,
    pid: u32,
    parent: Parent,
    /// When CRIU must have answered; past it, CRIU is killed.
    deadline: Option<std::time::Instant>,
}

impl Swrk {
    /// Start `criu swrk 3`, its end of the socket pair at descriptor 3. A CRIU that is our
    /// child ends with us (`PR_SET_PDEATHSIG`): a killed helper leaves no CRIU behind.
    pub fn start(how: Spawn<'_>) -> Result<Swrk> {
        Swrk::start_binary(&binary()?, how)
    }

    fn start_binary(binary: &Path, how: Spawn<'_>) -> Result<Swrk> {
        use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};
        let (ours, theirs) = socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )
        .map_err(|e| {
            Error::io(
                "cannot start CRIU",
                &e.into(),
                "check the open file limit (`ulimit -n`)",
            )
        })?;
        let program = CString::new(binary.as_os_str().as_encoded_bytes()).map_err(|_| {
            Error::new(
                ErrorKind::InvalidInput,
                "cannot start CRIU",
                format!("its path {} has a NUL byte", binary.display()),
                "set PODBAG_CRIU to a plain path",
            )
        })?;
        let null = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/null")
            .map_err(|e| Error::io("cannot start CRIU", &e, "check /dev/null"))?;
        let mut places: Vec<(i32, RawFd)> = vec![(3, theirs.as_raw_fd())];
        places.extend(how.inherit.iter().map(|(n, fd)| (*n, fd.as_raw_fd())));
        if places.len() > MAX_PLACES {
            return Err(Error::new(
                ErrorKind::Internal,
                "cannot start CRIU",
                format!("{} descriptors to pass, at most {MAX_PLACES}", places.len()),
                "report this bug",
            ));
        }
        let die_with = (how.parent == Parent::Caller).then(std::process::id);
        let pid = crate::linux::fork_as(how.cgroup, how.parent)
            .map_err(|e| Error::io("cannot start CRIU", &e, "check the process limit"))?;
        if pid == 0 {
            // The child: only async-signal-safe calls until execv.
            child(&program, null.as_raw_fd(), &places, die_with);
        }
        Ok(Swrk {
            socket: ours,
            pid,
            parent: how.parent,
            deadline: None,
        })
    }

    /// From now on, kill CRIU and fail when it has not answered by `at`.
    pub fn set_deadline(&mut self, at: std::time::Instant) {
        self.deadline = Some(at);
    }

    /// CRIU's process ID.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Send one request and wait for its answer. Notifications on the way go to `notify`
    /// (the script name, and the descriptor that came with it) and are acknowledged.
    /// `log` is CRIU's log file, read for the error lines when it fails.
    pub fn call(
        &mut self,
        req: &CriuReq,
        log: &Path,
        notify: &mut dyn FnMut(&str, Option<OwnedFd>) -> Result<()>,
    ) -> Result<CriuResp> {
        let failed = |why: String| {
            let lines = std::fs::read_to_string(log).unwrap_or_default();
            let errors = log_errors(&lines);
            Error::new(
                ErrorKind::Runtime,
                "CRIU failed",
                if errors.is_empty() {
                    why
                } else {
                    format!("{why}: {errors}")
                },
                format!("see {}", log.display()),
            )
        };
        self.send(req)?;
        loop {
            if !self.answers_in_time()? {
                // SAFETY: a signal to the CRIU this Swrk started.
                unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGKILL) };
                // Capture a bounded excerpt of the dump log now: the caller removes the
                // staging directory (and this log with it) before reporting the failure.
                let why = match read_log_excerpt(log) {
                    Ok(excerpt) if !excerpt.is_empty() => format!(
                        "CRIU did not answer in the time allowed, and was stopped:\n{excerpt}"
                    ),
                    Ok(_) => "CRIU did not answer in the time allowed, and was stopped \
                              (dump log was empty)"
                        .to_string(),
                    Err(err) => format!(
                        "CRIU did not answer in the time allowed, and was stopped \
                         (could not read dump log: {err})"
                    ),
                };
                return Err(Error::new(
                    ErrorKind::Runtime,
                    TOO_SLOW,
                    why,
                    "give it a longer timeout",
                ));
            }
            let Some((resp, fd)) = self.receive()? else {
                return Err(failed("criu ended without an answer".to_string()));
            };
            if resp.r#type == CriuReqType::Notify as i32 {
                let script = resp
                    .notify
                    .as_ref()
                    .and_then(|n| n.script.clone())
                    .unwrap_or_default();
                notify(&script, fd)?;
                self.send(&CriuReq {
                    r#type: CriuReqType::Notify as i32,
                    notify_success: Some(true),
                    ..Default::default()
                })?;
                continue;
            }
            if resp.r#type != req.r#type {
                continue;
            }
            if !resp.success {
                let why = match (&resp.cr_errmsg, resp.cr_errno) {
                    (Some(m), _) if !m.is_empty() => m.clone(),
                    (_, Some(n)) => format!("errno {n}"),
                    _ => "it reported a failure".to_string(),
                };
                return Err(failed(why));
            }
            return Ok(resp);
        }
    }

    fn send(&self, req: &CriuReq) -> Result<()> {
        rustix::net::send(
            &self.socket,
            &req.encode_to_vec(),
            rustix::net::SendFlags::empty(),
        )
        .map(drop)
        .map_err(|e| {
            Error::io(
                "cannot talk to CRIU",
                &e.into(),
                "check that criu still runs",
            )
        })
    }

    /// Whether CRIU has something to say before the deadline (always, without one).
    fn answers_in_time(&self) -> Result<bool> {
        let Some(deadline) = self.deadline else {
            return Ok(true);
        };
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let mut fd = libc::pollfd {
                fd: self.socket.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = i32::try_from(left.as_millis()).unwrap_or(i32::MAX);
            // SAFETY: one pollfd that lives for the call.
            match unsafe { libc::poll(&mut fd, 1, ms) } {
                0 => return Ok(false),
                n if n > 0 => return Ok(true),
                _ => {
                    let e = std::io::Error::last_os_error();
                    if e.kind() != std::io::ErrorKind::Interrupted {
                        return Err(Error::io("cannot talk to CRIU", &e, "try again"));
                    }
                }
            }
        }
    }

    /// One message from CRIU and the descriptor that came with it; `None` at the end.
    fn receive(&self) -> Result<Option<(CriuResp, Option<OwnedFd>)>> {
        use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
        let mut buf = vec![0u8; MAX_MESSAGE];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let got = loop {
            let mut iov = [std::io::IoSliceMut::new(&mut buf)];
            match recvmsg(
                &self.socket,
                &mut iov,
                &mut control,
                RecvFlags::CMSG_CLOEXEC,
            ) {
                Err(rustix::io::Errno::INTR) => continue,
                other => break other,
            }
        }
        .map_err(|e| {
            Error::io(
                "cannot talk to CRIU",
                &e.into(),
                "check that criu still runs",
            )
        })?;
        let mut fd = None;
        for message in control.drain() {
            if let RecvAncillaryMessage::ScmRights(fds) = message {
                for received in fds {
                    fd.get_or_insert(received);
                }
            }
        }
        if got.bytes == 0 {
            return Ok(None);
        }
        let resp = CriuResp::decode(&buf[..got.bytes]).map_err(|e| {
            Error::new(
                ErrorKind::Runtime,
                "cannot read CRIU's answer",
                e.to_string(),
                "check that criu is version 4",
            )
        })?;
        Ok(Some((resp, fd)))
    }

    /// Close the connection (CRIU exits) and reap CRIU when it is our child.
    pub fn end(self) {
        drop(self.socket);
        if self.parent == Parent::Caller {
            let _ = crate::linux::wait(self.pid);
        }
    }
}

/// The most descriptors CRIU inherits (the socket included).
const MAX_PLACES: usize = 16;

/// The forked child: descriptors in place, then `criu swrk 3`.
fn child(program: &CString, null: RawFd, places: &[(i32, RawFd)], die_with: Option<u32>) -> ! {
    // Move every source above all the numbers in play first, so no dup2 overwrites a
    // source. No allocation here: the parent may have had other threads.
    let above = places
        .iter()
        .map(|(to, from)| (*to).max(*from).max(null))
        .max()
        .unwrap_or(2)
        + 1;
    let mut moved = [(0, 0); MAX_PLACES];
    // SAFETY: the forked child of a fork; these are plain system calls on descriptors this
    // process owns, and execv takes NUL-terminated strings that live until it runs.
    unsafe {
        if places.len() > MAX_PLACES {
            libc::_exit(127);
        }
        if let Some(parent) = die_with
            && (libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                || libc::getppid() as u32 != parent)
        {
            libc::_exit(127);
        }
        for (slot, (to, from)) in moved.iter_mut().zip(places) {
            let high = libc::fcntl(*from, libc::F_DUPFD_CLOEXEC, above);
            if high < 0 {
                libc::_exit(127);
            }
            *slot = (*to, high);
        }
        for (to, from) in [(0, null), (1, null), (2, null)]
            .iter()
            .chain(&moved[..places.len()])
        {
            if libc::dup2(*from, *to) < 0 {
                libc::_exit(127);
            }
        }
        let args = [
            c"criu".as_ptr(),
            c"swrk".as_ptr(),
            c"3".as_ptr(),
            std::ptr::null(),
        ];
        libc::execv(program.as_ptr(), args.as_ptr());
        libc::_exit(127);
    }
}

/// The CRIU version, `major.minor[.sublevel]`.
pub fn version() -> Result<String> {
    let mut swrk = Swrk::start(Spawn {
        parent: Parent::Caller,
        cgroup: None,
        inherit: Vec::new(),
    })?;
    let answer = swrk.call(
        &CriuReq {
            r#type: CriuReqType::Version as i32,
            ..Default::default()
        },
        Path::new("/dev/null"),
        &mut |_, _| Ok(()),
    );
    swrk.end();
    let v = answer?.version.ok_or_else(|| {
        Error::new(
            ErrorKind::Runtime,
            "cannot read the CRIU version",
            "CRIU sent none",
            "install criu 4",
        )
    })?;
    Ok(match v.sublevel {
        Some(s) => format!("{}.{}.{s}", v.major_number, v.minor_number),
        None => format!("{}.{}", v.major_number, v.minor_number),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs root: dev/root-lib-tests.sh"]
    fn criu_logs_get_the_container_file_label_as_root() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("dump.log");
        labelled_log(&log, None).unwrap();
        assert!(!log.exists());
        let label = "system_u:object_r:container_file_t:s0:c1,c2";
        labelled_log(&log, Some(label)).unwrap();
        let mut buf = [0u8; 128];
        let n = rustix::fs::lgetxattr(&log, c"security.selinux", &mut buf).unwrap();
        assert_eq!(&buf[..n], label.as_bytes());
    }

    #[test]
    fn log_errors_keeps_errors_and_what_led_to_them() {
        let mut lines: Vec<String> = (1..=10).map(|i| format!("(00.0) line {i}")).collect();
        lines[7] = "(00.1) Error (criu/mount.c:1): no mapping for /etc/hosts".to_string();
        let out = log_errors(&lines.join("\n"));
        assert_eq!(out, lines[2..8].join("\n"));
    }

    #[test]
    fn log_excerpt_prefers_errors_and_falls_back_to_the_tail() {
        // No error (CRIU stopped mid-dump): the last lines, at most 20.
        let log = (1..=30)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            log_excerpt(&log),
            (11..=30)
                .map(|i| format!("line {i}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        // With an error near the end: the error lines plus any trailing lines without duplication.
        let mut lines: Vec<String> = (1..=10).map(|i| format!("line {i}")).collect();
        lines[7] = "Error (criu/mount.c:1): no mapping".to_string();
        let excerpt = log_excerpt(&lines.join("\n"));
        assert_eq!(excerpt, lines[2..10].join("\n"));
        assert_eq!(log_excerpt(""), "");
    }

    #[test]
    fn log_excerpt_appends_tail_after_early_recoverable_error() {
        let mut lines: Vec<String> = (1..=60).map(|i| format!("step {i}")).collect();
        lines[2] = "Error (criu/files.c:1): recoverable probe error".to_string();
        let excerpt = log_excerpt(&lines.join("\n"));
        assert!(excerpt.contains("recoverable probe error"));
        assert!(excerpt.contains("\n...\n"));
        assert!(excerpt.contains("step 41"));
        assert!(excerpt.ends_with("step 60"));

        // When the error is already on the final line, do not repeat it.
        let mut end_err: Vec<String> = (1..=30).map(|i| format!("step {i}")).collect();
        end_err[29] = "Error (criu/cr-dump.c:2): fatal at end".to_string();
        assert_eq!(log_excerpt(&end_err.join("\n")), end_err[24..30].join("\n"));
    }

    #[test]
    fn read_log_excerpt_bounds_large_files_and_distinguishes_empty_from_missing() {
        let tmp = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(err) => panic!("failed to create tempdir: {err}"),
        };
        let missing = tmp.path().join("missing.log");
        match read_log_excerpt(&missing) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            other => panic!("expected NotFound for missing log, got {other:?}"),
        }

        let empty = tmp.path().join("empty.log");
        if let Err(err) = std::fs::write(&empty, b"") {
            panic!("failed to write empty log: {err}");
        }
        match read_log_excerpt(&empty) {
            Ok(excerpt) => assert_eq!(excerpt, ""),
            Err(err) => panic!("expected Ok empty excerpt, got {err}"),
        }

        // Write > 2x MAX_LOG_EXCERPT_BYTES so the reader seeks to the tail and
        // never loads the whole file into memory.
        let big = tmp.path().join("big.log");
        let mut content = String::new();
        for i in 1..=5000 {
            content.push_str(&format!(
                "(00.000) dump step {i:05}: padding-padding-padding\n"
            ));
        }
        assert!(content.len() as u64 > MAX_LOG_EXCERPT_BYTES * 2);
        if let Err(err) = std::fs::write(&big, &content) {
            panic!("failed to write big log: {err}");
        }
        let excerpt = match read_log_excerpt(&big) {
            Ok(text) => text,
            Err(err) => panic!("expected Ok excerpt for big log, got {err}"),
        };
        let excerpt_lines: Vec<&str> = excerpt.lines().collect();
        assert_eq!(excerpt_lines.len(), 20);
        assert!(
            excerpt_lines
                .first()
                .is_some_and(|line| line.contains("dump step 04981"))
        );
        assert!(
            excerpt_lines
                .last()
                .is_some_and(|line| line.contains("dump step 05000"))
        );
    }

    #[test]
    fn read_log_excerpt_preserves_complete_error_at_window_boundary() {
        let tmp = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(err) => panic!("failed to create tempdir: {err}"),
        };
        let path = tmp.path().join("boundary-error.log");
        let error_line = "Error (criu/cr-dump.c:99): exact boundary failure\n";
        let trailing_len = MAX_LOG_EXCERPT_BYTES as usize - error_line.len();
        let mut tail = String::with_capacity(MAX_LOG_EXCERPT_BYTES as usize);
        tail.push_str(error_line);
        while tail.len() + 20 <= MAX_LOG_EXCERPT_BYTES as usize {
            tail.push_str("after-error line...\n");
        }
        let rem = MAX_LOG_EXCERPT_BYTES as usize - tail.len();
        if rem > 0 {
            tail.push_str(&"x".repeat(rem - 1));
            tail.push('\n');
        }
        assert_eq!(tail.len(), MAX_LOG_EXCERPT_BYTES as usize);
        assert!(trailing_len > 0);

        // Prepend a complete line ending in '\n' so error_line starts at exact -64 KiB.
        let mut full = String::from("prefix line before window\n");
        full.push_str(&tail);
        if let Err(err) = std::fs::write(&path, &full) {
            panic!("failed to write boundary-error log: {err}");
        }

        let excerpt = match read_log_excerpt(&path) {
            Ok(text) => text,
            Err(err) => panic!("expected Ok excerpt for boundary-error log, got {err}"),
        };
        assert!(
            excerpt.contains("exact boundary failure"),
            "complete error line at tail boundary was dropped: {excerpt:?}"
        );
    }

    #[test]
    fn read_log_excerpt_never_returns_empty_for_nonempty_single_long_line() {
        let tmp = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(err) => panic!("failed to create tempdir: {err}"),
        };
        for (name, trailing_nl) in [("long-with-nl.log", true), ("long-no-nl.log", false)] {
            let path = tmp.path().join(name);
            let mut content = "A".repeat(MAX_LOG_EXCERPT_BYTES as usize + 128);
            content.push_str("Error: tail-marker");
            if trailing_nl {
                content.push('\n');
            }
            if let Err(err) = std::fs::write(&path, &content) {
                panic!("failed to write {name}: {err}");
            }
            let excerpt = match read_log_excerpt(&path) {
                Ok(text) => text,
                Err(err) => panic!("expected Ok excerpt for {name}, got {err}"),
            };
            assert!(
                !excerpt.is_empty(),
                "nonempty file {name} produced an empty excerpt"
            );
            assert!(
                excerpt.contains("tail-marker"),
                "expected tail marker in excerpt for {name}"
            );
        }
    }

    #[test]
    fn find_binary_prefers_the_setting_then_path() {
        let exists = |p: &Path| p == Path::new("/opt/criu") || p == Path::new("/b/criu");
        assert_eq!(
            find_binary(Some("/opt/criu"), Some("/a:/b"), &exists),
            Some(PathBuf::from("/opt/criu"))
        );
        assert_eq!(
            find_binary(None, Some("/a:/b"), &exists),
            Some(PathBuf::from("/b/criu"))
        );
        assert_eq!(find_binary(None, Some("/a:/b"), &|_| false), None);
    }

    #[test]
    fn a_criu_that_does_not_answer_is_stopped_at_the_deadline() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("criu");
        std::fs::write(&fake, "#!/bin/sh\nexec sleep 600\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut swrk = Swrk::start_binary(
            &fake,
            Spawn {
                parent: Parent::Caller,
                cgroup: None,
                inherit: Vec::new(),
            },
        )
        .unwrap();
        let pid = swrk.pid();
        let start = std::time::Instant::now();
        swrk.set_deadline(start + std::time::Duration::from_millis(300));
        let err = swrk
            .call(
                &CriuReq {
                    r#type: CriuReqType::Version as i32,
                    ..Default::default()
                },
                Path::new("/dev/null"),
                &mut |_, _| Ok(()),
            )
            .unwrap_err();
        assert_eq!(err.what, TOO_SLOW);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        swrk.end();
        // Reaped by end(): gone.
        // SAFETY: signal 0 only asks whether the process exists.
        assert_ne!(unsafe { libc::kill(pid as libc::pid_t, 0) }, 0);
    }

    #[test]
    #[ignore = "needs root and criu: dev/root-lib-tests.sh"]
    fn criu_answers_a_version_request_as_root() {
        let v = version().unwrap();
        assert!(v.starts_with("4."), "{v}");
    }
}
