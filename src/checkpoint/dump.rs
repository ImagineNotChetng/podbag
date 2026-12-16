//! `podbag __checkpoint <id> '<json>'`: the checkpoint of a running container, in CRI-O's
//! archive layout. The container keeps running.
//!
//! The helper freezes the container's cgroup, has CRIU dump its processes (leaving them
//! running), writes the changes of its root filesystem and the metadata files, thaws it,
//! and tars it all to the location. A failure at any step thaws the container and leaves
//! nothing at the location.

use super::archive::{self, ConfigDump, Kind, Namespaces, PodbagDump};
use super::criu::{self, Spawn, Swrk};
use super::mounts::{self, ExternalMount};
use super::rpc::{CriuCgMode, CriuNetworkLockMethod, CriuOpts, CriuReq, CriuReqType, ExtMountMap};
use crate::cgroup::freezer;
use crate::helper::{StatusChannel, StatusMessage};
use crate::spec::{ContainerSpec, Namespace, Rootfs};
use crate::state::{self, Status};
use crate::volume::MountSource;
use crate::{Error, ErrorKind, Result, paths};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What `__checkpoint` receives on its command line.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DumpRequest {
    /// Where the archive goes (an absolute path).
    pub location: String,
    /// Seconds CRIU may take; 0: CRIU's default.
    pub timeout: u32,
    /// When the container was created (nanoseconds since 1970).
    pub created_ns: i64,
    /// The image as the kubelet named it, and its ID.
    pub rootfs_image: String,
    pub rootfs_image_ref: String,
    /// The annotations of `spec.dump`.
    pub annotations: BTreeMap<String, String>,
}

/// Refuse what podbag cannot checkpoint and restore.
pub fn supported(spec: &ContainerSpec, rootless: bool) -> Result<()> {
    let refuse = |why: &str| {
        Err(Error::new(
            ErrorKind::Unsupported,
            format!("cannot checkpoint container {}", spec.name),
            why,
            "see `podbag cri` limits in docs/usage.md",
        ))
    };
    if rootless {
        return refuse("podbag checkpoints containers only as root");
    }
    if let Some(rt) = &spec.oci {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!("cannot checkpoint container {}", spec.name),
            format!(
                "it runs with the runtime handler {:?}, an OCI runtime: podbag checkpoints \
                 only the containers of its own runtime handler",
                rt.handler
            ),
            "run the pod with podbag's own runtime handler (no runtimeClassName)",
        ));
    }
    if spec.namespaces.user.is_some() {
        return refuse(
            "its pod has a user namespace of its own (hostUsers: false): CRIU would restore \
             it as a new user namespace, without the pod's, and its idmapped mounts as plain \
             binds",
        );
    }
    if matches!(spec.rootfs, Rootfs::Dir { .. }) {
        return refuse("its root filesystem is a folder, not an image");
    }
    if spec.namespaces.pid != Namespace::Own {
        return refuse("it shares a PID namespace");
    }
    if spec.stdin_fifo.is_some() || (spec.interactive && !spec.tty) {
        return refuse("it reads input (stdin)");
    }
    for m in &spec.mounts {
        match &m.source {
            MountSource::Bind { propagation, .. } if !propagation.is_private() => {
                return refuse(&format!("its mount at {} has propagation", m.target));
            }
            MountSource::Nfs { .. } | MountSource::Driver { .. } => {
                return refuse(&format!(
                    "its mount at {} is an NFS or driver volume",
                    m.target
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The helper's entry point: reports `done` or `failed` on the status channel.
pub fn dump_main(id: &str, json: &str) -> i32 {
    let mut status = StatusChannel::take();
    match run(id, json) {
        Ok(()) => {
            status.report(&StatusMessage::Done {
                output: serde_json::Value::Null,
            });
            0
        }
        Err(e) => {
            eprintln!("podbag: {e}");
            status.fail(e)
        }
    }
}

/// Removes the staging directory when the dump ends, whatever happened.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Seconds a checkpoint may take when the CRI gives no timeout.
pub const DEFAULT_TIMEOUT: u32 = 120;

/// How long the server waits beyond the helper's own limit before it stops the helper.
pub const MARGIN: Duration = Duration::from_secs(30);

/// How long CRIU and the rest of the dump may take, for the CRI's `timeout` (seconds; 0:
/// the default).
pub fn limit(timeout: u32) -> Duration {
    Duration::from_secs(u64::from(if timeout > 0 {
        timeout
    } else {
        DEFAULT_TIMEOUT
    }))
}

/// Run `wait` (which returns when the process `pid` has ended) with a watchdog that kills
/// the process after `limit`. Returns what `wait` returned, and whether it was killed.
pub fn run_with_deadline<T>(pid: u32, limit: Duration, wait: impl FnOnce() -> T) -> (T, bool) {
    use std::os::fd::FromRawFd;
    // A pidfd names this process even after it was reaped: no other gets the signal.
    // SAFETY: pidfd_open has no memory arguments; a new descriptor or -1 comes back.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    // SAFETY: a fresh descriptor that nothing else owns.
    let pidfd = (fd >= 0).then(|| unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) });
    let (done, ended) = std::sync::mpsc::channel::<()>();
    let watchdog = std::thread::spawn(move || {
        let late = matches!(
            ended.recv_timeout(limit),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        );
        if late && let Some(pidfd) = &pidfd {
            // SAFETY: a signal through a pidfd we own; no memory arguments but a null info.
            unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    pidfd.as_raw_fd(),
                    libc::SIGKILL,
                    std::ptr::null::<libc::siginfo_t>(),
                    0,
                )
            };
        }
        late
    });
    let out = wait();
    drop(done);
    (out, watchdog.join().unwrap_or(false))
}

/// The CRIU dump log still staged by a stopped helper, as a bounded excerpt for the
/// failure report. Read it before [`clean_after_timeout`] removes the work folder:
/// afterwards the log is gone. Returns `Ok("")` when the file exists and is empty,
/// or `Err` when the data directory or log file cannot be read.
pub fn staged_dump_log(id: &str) -> std::result::Result<String, String> {
    let dirs = paths::dirs().map_err(|err| format!("could not resolve data dirs: {err}"))?;
    let log = dirs
        .container_dir(id)
        .join("checkpoint.work")
        .join(archive::DUMP_LOG);
    criu::read_log_excerpt(&log).map_err(|err| format!("could not read {}: {err}", log.display()))
}

/// After a helper was stopped at its deadline: thaw the container (unless it was paused),
/// and remove the half-written archive and the work folder.
pub fn clean_after_timeout(id: &str, location: &str) {
    let Ok(dirs) = paths::dirs() else { return };
    if let Ok(st) = state::read_state(&dirs, id)
        && let Some(cgroup) = &st.cgroup
    {
        let _ = thaw_unless_paused(Path::new(cgroup), st.paused);
    }
    let _ = std::fs::remove_file(format!("{location}.part"));
    let _ = std::fs::remove_dir_all(dirs.container_dir(id).join("checkpoint.work"));
}

/// A helper killed in the middle of a freeze leaves `cgroup.freeze` at 1 before the
/// kernel says `frozen 1`: either one means the group must be thawed.
fn thaw_unless_paused(cgroup: &Path, paused: bool) -> std::io::Result<()> {
    let asked =
        std::fs::read_to_string(cgroup.join("cgroup.freeze")).is_ok_and(|v| v.trim() == "1");
    if paused || !(asked || freezer::frozen(cgroup) == Some(true)) {
        return Ok(());
    }
    freezer::set(cgroup, false, freezer::LIMIT)
}

/// Thaws the container when the dump ends, if this helper froze it.
struct Frozen(Option<PathBuf>);

impl Frozen {
    fn thaw(&mut self) -> Result<()> {
        if let Some(dir) = self.0.take() {
            freezer::set(&dir, false, freezer::LIMIT).map_err(|e| {
                Error::io(
                    "cannot thaw the container after its checkpoint",
                    &e,
                    format!("write 0 to {}/cgroup.freeze", dir.display()),
                )
            })?;
        }
        Ok(())
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        let _ = self.thaw();
    }
}

fn run(id: &str, json: &str) -> Result<()> {
    let started = std::time::Instant::now();
    crate::id::check(id)?;
    let dirs = paths::dirs()?;
    let request: DumpRequest = serde_json::from_str(json).map_err(|e| {
        Error::new(
            ErrorKind::Internal,
            "cannot read a checkpoint request",
            e.to_string(),
            "report this bug",
        )
    })?;
    let spec = state::read_config(&dirs, id)?;
    let st = state::read_state(&dirs, id)?;
    let not_running = || {
        Error::new(
            ErrorKind::Conflict,
            format!("container {id} is not running"),
            "only a running container has processes to checkpoint",
            "start it first",
        )
    };
    let (Status::Running, Some(pid), Some(cgroup)) = (st.status, st.pid, st.cgroup.clone()) else {
        return Err(not_running());
    };
    // SAFETY: geteuid has no preconditions.
    let rootless = unsafe { libc::geteuid() } != 0;
    supported(&spec, rootless)?;
    criu::binary()?;
    let Rootfs::Overlay { upper, lower, .. } = &spec.rootfs else {
        unreachable!("supported() refuses a folder rootfs");
    };

    // 2. The staging directory.
    let work = dirs.container_dir(id).join("checkpoint.work");
    let _ = std::fs::remove_dir_all(&work);
    let staging = Staging(work);
    let io_fail = |what: &str| {
        let what = what.to_string();
        move |e: std::io::Error| Error::io(what.clone(), &e, "check the free disk space")
    };
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&staging.0)
            .map_err(io_fail("cannot make the checkpoint's work folder"))?;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(staging.0.join(archive::CHECKPOINT_DIR))
            .map_err(io_fail("cannot make the checkpoint's work folder"))?;
    }

    let label = spec.security.mount_label.as_deref();
    criu::labelled_log(&staging.0.join(archive::DUMP_LOG), label)?;

    // 3. What the restore needs: stdio, external mounts, namespaces.
    let gone = |e: std::io::Error| {
        Error::io(
            format!("cannot read the processes of container {}", spec.name),
            &e,
            "check that the container is still running",
        )
    };
    let descriptors = (0..3)
        .map(|n| {
            std::fs::read_link(format!("/proc/{pid}/fd/{n}"))
                .map(|p| p.to_string_lossy().into_owned())
                .map_err(gone)
        })
        .collect::<Result<Vec<String>>>()?;
    let theirs = std::fs::read_to_string(format!("/proc/{pid}/mountinfo")).map_err(gone)?;
    let ours = std::fs::read_to_string("/proc/self/mountinfo").map_err(gone)?;
    // Image volumes come from the new container's settings at a restore, as binds.
    let images: Vec<&str> = spec
        .mounts
        .iter()
        .filter(|m| matches!(m.source, MountSource::Image { .. }))
        .map(|m| m.target.as_str())
        .collect();
    let externals: Vec<ExternalMount> =
        mounts::externals(&mounts::parse(&theirs), &mounts::parse(&ours), &images)?
            .into_iter()
            .map(|(key, source)| ExternalMount {
                from_spec: spec.mounts.iter().any(|m| m.target == key)
                    || spec.devices.iter().any(|d| d.container == key),
                dir: if source.is_empty() {
                    std::fs::metadata(format!("/proc/{pid}/root{key}"))
                } else {
                    std::fs::metadata(&source)
                }
                .is_ok_and(|m| m.is_dir()),
                key,
                source,
            })
            .collect();
    let kind = |ns: &Namespace| match ns {
        Namespace::Join { .. } => Kind::Pod,
        _ => Kind::Host,
    };
    let namespaces = Namespaces {
        net: kind(&spec.namespaces.net),
        ipc: kind(&spec.namespaces.ipc),
        uts: kind(&spec.namespaces.uts),
    };
    let net_inode = match &spec.namespaces.net {
        Namespace::Join { path } => Some(
            rustix::fs::stat(path.as_str())
                .map_err(|e| gone(e.into()))?
                .st_ino,
        ),
        _ => None,
    };

    // 4. Freeze, unless it is frozen already (paused).
    let cgroup = PathBuf::from(cgroup);
    let mut frozen = Frozen(None);
    if !st.paused && freezer::frozen(&cgroup) != Some(true) {
        freezer::set(&cgroup, true, freezer::LIMIT).map_err(|e| {
            Error::io(
                format!("cannot freeze container {}", spec.name),
                &e,
                "try again",
            )
        })?;
        frozen.0 = Some(cgroup.clone());
    }

    // 5. CRIU's dump.
    let open_dir = |p: &Path| {
        std::fs::File::open(p).map_err(io_fail("cannot open the checkpoint's work folder"))
    };
    let images = open_dir(&staging.0.join(archive::CHECKPOINT_DIR))?;
    let work_dir = open_dir(&staging.0)?;
    let opts = CriuOpts {
        images_dir_fd: images.as_raw_fd(),
        work_dir_fd: Some(work_dir.as_raw_fd()),
        log_file: Some(archive::DUMP_LOG.to_string()),
        log_level: Some(4),
        pid: Some(pid as i32),
        leave_running: Some(true),
        manage_cgroups: Some(true),
        manage_cgroups_mode: Some(CriuCgMode::Soft as i32),
        freeze_cgroup: Some(cgroup.display().to_string()),
        ext_mnt: externals
            .iter()
            .map(|m| ExtMountMap {
                key: m.key.clone(),
                val: m.key.clone(),
            })
            .collect(),
        external: net_inode
            .map(|ino| format!("net[{ino}]:extRootNetNS"))
            .into_iter()
            .collect(),
        tcp_established: Some(true),
        network_lock: Some(CriuNetworkLockMethod::Skip as i32),
        file_locks: Some(true),
        orphan_pts_master: Some(spec.tty),
        timeout: (request.timeout > 0).then_some(request.timeout),
        ..Default::default()
    };
    let mut swrk = Swrk::start(Spawn {
        parent: crate::linux::Parent::Caller,
        cgroup: None,
        inherit: Vec::new(),
    })?;
    swrk.set_deadline(started + limit(request.timeout));
    let dumped = swrk.call(
        &CriuReq {
            r#type: CriuReqType::Dump as i32,
            opts: Some(opts),
            ..Default::default()
        },
        &staging.0.join(archive::DUMP_LOG),
        &mut |_, _| Ok(()),
    );
    swrk.end();
    dumped?;

    // 6. The container's log so far.
    if let Some(log) = spec.cri_log.as_deref().filter(|l| Path::new(l).is_file()) {
        std::fs::copy(log, staging.0.join(archive::LOG_FILE))
            .map_err(io_fail("cannot copy the container's log"))?;
    }

    // 7. The changes of its root filesystem.
    let diff = std::fs::File::create(staging.0.join(archive::ROOTFS_DIFF))
        .map_err(io_fail("cannot write the root filesystem's changes"))?;
    let mut diff = std::io::BufWriter::new(diff);
    let deleted = crate::build::layer::write_diff(
        Path::new(upper),
        Path::new(&format!("/proc/{pid}/root")),
        Path::new(lower),
        crate::build::layer::XattrSpace::Trusted,
        &mut diff,
    )
    .and_then(|d| std::io::Write::flush(&mut diff).map(|()| d))
    .map_err(io_fail("cannot write the root filesystem's changes"))?;
    drop(diff);
    if !deleted.is_empty() {
        write_json(&staging.0.join(archive::DELETED_FILES), &deleted)?;
    }

    // 8. Thaw.
    frozen.thaw()?;

    // 9. The metadata.
    let config = ConfigDump {
        id: id.to_string(),
        name: spec.name.clone(),
        rootfs_image: request.rootfs_image.clone(),
        rootfs_image_ref: request.rootfs_image_ref.clone(),
        rootfs_image_name: spec.image_name.clone().unwrap_or_default(),
        runtime: "podbag".to_string(),
        created_time: archive::time_of(request.created_ns),
        checkpointed_time: archive::time_of(crate::cri::records::now_ns()),
        restored_time: archive::ZERO_TIME.to_string(),
        restored: false,
    };
    write_json(&staging.0.join(archive::CONFIG_DUMP), &config)?;
    write_json(
        &staging.0.join(archive::SPEC_DUMP),
        &archive::spec_dump(&spec, &request.annotations),
    )?;
    let podbag = PodbagDump {
        version: 1,
        tty: spec.tty,
        descriptors,
        namespaces,
        mounts: externals,
    };
    write_json(&staging.0.join(archive::PODBAG_DUMP), &podbag)?;

    // 10. The archive.
    archive::write(&staging.0, Path::new(&request.location))
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| {
        Error::new(
            ErrorKind::Internal,
            "cannot encode the checkpoint's metadata",
            e.to_string(),
            "report this bug",
        )
    })?;
    std::fs::write(path, bytes).map_err(|e| {
        Error::io(
            format!("cannot write {}", path.display()),
            &e,
            "check the free disk space",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volume::{Mount, Propagation};

    fn cri_like() -> ContainerSpec {
        let mut spec = crate::spec::spec_fixture();
        spec.rootfs = Rootfs::Overlay {
            lower: "/l".into(),
            upper: "/u".into(),
            work: "/w".into(),
            merged: "/m".into(),
            data: None,
        };
        spec.mounts = vec![Mount {
            source: MountSource::Bind {
                path: "/srv".into(),
                propagation: Propagation::Private,
                shallow_ro: false,
            },
            target: "/data".into(),
            read_only: false,
            copy_up: false,
        }];
        spec
    }

    #[test]
    fn the_watchdog_kills_a_helper_past_its_deadline() {
        let mut child = std::process::Command::new("sleep")
            .arg("600")
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        let (status, fired) =
            run_with_deadline(child.id(), Duration::from_millis(200), || child.wait());
        assert!(fired);
        assert!(!status.unwrap().success());
        assert!(start.elapsed() < Duration::from_secs(5));
        // In time: no signal.
        let mut quick = std::process::Command::new("true").spawn().unwrap();
        let (status, fired) =
            run_with_deadline(quick.id(), Duration::from_secs(10), || quick.wait());
        assert!(!fired);
        assert!(status.unwrap().success());
    }

    #[test]
    fn a_helper_killed_mid_freeze_leaves_no_freeze_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let cg = tmp.path();
        // The freeze was asked for, and the kernel has not finished it.
        std::fs::write(cg.join("cgroup.freeze"), "1\n").unwrap();
        std::fs::write(cg.join("cgroup.events"), "populated 1\nfrozen 0\n").unwrap();
        thaw_unless_paused(cg, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(cg.join("cgroup.freeze")).unwrap(),
            "0"
        );
    }

    #[test]
    fn a_timed_out_checkpoint_thaws_unless_paused() {
        let tmp = tempfile::tempdir().unwrap();
        let cg = tmp.path();
        // A fake frozen group. Paused by the user: it stays frozen.
        std::fs::write(cg.join("cgroup.freeze"), "1").unwrap();
        std::fs::write(cg.join("cgroup.events"), "populated 1\nfrozen 1\n").unwrap();
        thaw_unless_paused(cg, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(cg.join("cgroup.freeze")).unwrap(),
            "1"
        );
        // Not paused: thawed. A thread flips cgroup.events as the kernel would: at once
        // (a write in place shows an empty file for a moment).
        let (events, next) = (cg.join("cgroup.events"), cg.join("next"));
        let flip = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            std::fs::write(&next, "populated 1\nfrozen 0\n").unwrap();
            std::fs::rename(next, events).unwrap();
        });
        thaw_unless_paused(cg, false).unwrap();
        flip.join().unwrap();
        assert_eq!(
            std::fs::read_to_string(cg.join("cgroup.freeze")).unwrap(),
            "0"
        );
    }

    #[test]
    fn supported_refuses_what_criu_cannot_restore() {
        assert!(supported(&cri_like(), false).is_ok());
        let refused = |change: &dyn Fn(&mut ContainerSpec), rootless: bool| {
            let mut spec = cri_like();
            change(&mut spec);
            supported(&spec, rootless).map_err(|e| e.kind)
        };
        let no = Err(ErrorKind::Unsupported);
        assert_eq!(refused(&|_| {}, true), no);
        assert_eq!(
            refused(&|s| s.rootfs = Rootfs::Dir { path: "/r".into() }, false),
            no
        );
        assert_eq!(
            refused(
                &|s| s.namespaces.pid = Namespace::Join {
                    path: "/proc/1/ns/pid".into()
                },
                false
            ),
            no
        );
        assert_eq!(refused(&|s| s.namespaces.pid = Namespace::Host, false), no);
        assert_eq!(
            refused(&|s| s.stdin_fifo = Some("/x/stdin".into()), false),
            no
        );
        assert_eq!(refused(&|s| s.interactive = true, false), no);
        assert_eq!(
            refused(
                &|s| s.mounts[0].source = MountSource::Bind {
                    path: "/srv".into(),
                    propagation: Propagation::HostToContainer,
                    shallow_ro: false,
                },
                false
            ),
            no
        );
        assert_eq!(
            refused(
                &|s| s.mounts[0].source = MountSource::Driver {
                    name: "v".into(),
                    driver: "d".into(),
                },
                false
            ),
            no
        );
        // An image volume is external: it comes from the new container at a restore.
        assert!(
            refused(
                &|s| s.mounts[0].source = MountSource::Image {
                    digest: "sha256:1".into(),
                    lower: "/l".into(),
                    data: None,
                    stage: "/s".into(),
                    sub_path: String::new(),
                },
                false
            )
            .is_ok()
        );
        // A pod with a user namespace of its own.
        assert_eq!(
            refused(
                &|s| s.namespaces.user = Some("/run/podbag/cri/ns/p/user".into()),
                false
            ),
            no
        );
        // A container of an OCI runtime handler: the error names the handler.
        let mut oci = cri_like();
        oci.oci = Some(crate::spec::OciRuntime {
            handler: "runc".into(),
            path: "/usr/sbin/runc".into(),
            root: "/run/x".into(),
            args: Vec::new(),
            cgroups_path: String::new(),
            systemd_cgroup: false,
        });
        let err = supported(&oci, false).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Unsupported);
        assert!(err.why.contains("\"runc\""), "{err:?}");
        // A terminal with input is the terminal's: it can be checkpointed.
        assert!(
            refused(
                &|s| {
                    s.interactive = true;
                    s.tty = true;
                },
                false
            )
            .is_ok()
        );
    }
}
