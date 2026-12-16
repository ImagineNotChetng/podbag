#![cfg(target_os = "linux")]
//! `podbag cri serve` with crictl: an image from a fake registry, a pod on the host's
//! network, a container in it, exec (direct and streamed), logs, stop and removal. As root
//! only (`dev/vm.sh test-root`), with crictl installed; skipped otherwise.

mod common;
use common::registry::{FakeRegistry, TarEntry, TestImage, alpine_layer, layer};
use common::*;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Serve {
    child: Child,
    socket: String,
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = crictl(&self.socket, &["rmp", "-fa"]);
        // `sudo` passes the signal on to podbag.
        let _ = Command::new("sudo")
            .args(["-n", "pkill", "-TERM", "-f"])
            .arg(format!("cri serve --socket {}", self.socket))
            .status();
        let _ = self.child.wait();
    }
}

/// Default crictl client timeout for regular CRI operations.
const CRICTL_TIMEOUT: &str = "60s";

/// Server-side checkpoint timeout sent in `CheckpointContainerRequest.timeout`.
/// Matches podbag's default CRIU dump limit (120s), giving a 150s server watchdog
/// (`120s + 30s` margin).
const CHECKPOINT_SERVER_TIMEOUT_SECS: i64 = 120;

/// Client-side deadline waiting on `RuntimeService/CheckpointContainer`: 30s longer
/// than the server watchdog (`150s`), decoupled from `CheckpointContainerRequest.timeout`
/// so the server finishes or returns its own `DeadlineExceeded` error with CRIU diagnostics.
const CHECKPOINT_CLIENT_TIMEOUT: Duration = Duration::from_secs(180);

fn crictl(socket: &str, args: &[&str]) -> Output {
    Command::new("sudo")
        .args([
            "-n",
            "crictl",
            "--config",
            "/dev/null",
            "--timeout",
            CRICTL_TIMEOUT,
        ])
        .arg(format!("--runtime-endpoint=unix://{socket}"))
        .arg(format!("--image-endpoint=unix://{socket}"))
        .args(args)
        .output()
        .unwrap()
}

fn ok(out: &Output) -> String {
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        stdout(out),
        stderr(out)
    );
    stdout(out)
}

fn ready() -> bool {
    if !root_mode() {
        eprintln!("skipped: the CRI runs as root (dev/vm.sh test-root)");
        return false;
    }
    let found = Command::new("crictl")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !found {
        eprintln!("skipped: crictl is not installed");
    }
    found
}

/// A running `podbag cri serve` with an image pulled, and a pod configuration.
struct Setup {
    // Dropped in this order: the server (and its pods) before the sandbox.
    serve: Serve,
    reg: FakeRegistry,
    sb: Sandbox,
    /// The sandbox's `cri` folder: the socket, `net.d`, `logs` and configurations.
    dir: PathBuf,
    image: String,
    pod_json: PathBuf,
}

/// Start `podbag cri serve` in a new sandbox, pull an Alpine image from a fake registry,
/// and write a pod configuration (`uid` "t-1") on the host's network.
fn start() -> Setup {
    start_in(Sandbox::new())
}

/// The sandbox's folder for `start_in` (the setup's `dir`).
fn cri_dir(sb: &Sandbox) -> PathBuf {
    sb.tmp.path().join("cri")
}

/// `start` in a sandbox of the caller's.
fn start_in(sb: Sandbox) -> Setup {
    start_with(sb, &[])
}

/// `start_in`, with `extra` arguments for `cri serve` (such as `--runtime-handlers`).
fn start_with(sb: Sandbox, extra: &[&str]) -> Setup {
    let reg = FakeRegistry::start(false);
    let image = format!("{}/test/cri:v1", reg.host);
    reg.push(
        "test/cri",
        "v1",
        &TestImage {
            layers: vec![alpine_layer()],
            config: serde_json::json!({
                "Env": ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"],
                "Cmd": ["sh"]
            }),
        },
    );
    let dir = cri_dir(&sb);
    std::fs::create_dir_all(dir.join("net.d")).unwrap();
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    let socket = dir.join("cri.sock").display().to_string();
    let child = sb
        .podbag()
        .args(["cri", "serve", "--socket", &socket, "--cni-conf-dir"])
        .arg(dir.join("net.d"))
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let serve = Serve { child, socket };
    let socket = serve.socket.clone();
    for _ in 0..100 {
        if crictl(&socket, &["version"]).status.success() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    ok(&crictl(&socket, &["pull", &image]));

    let pod_json = dir.join("pod.json");
    std::fs::write(
        &pod_json,
        serde_json::json!({
            "metadata": {"name": "t", "namespace": "default", "uid": "t-1"},
            "labels": {"tier": "test"},
            "log_directory": dir.join("logs"),
            "linux": {"security_context": {"namespace_options": {"network": 2, "pid": 1}}}
        })
        .to_string(),
    )
    .unwrap();
    Setup {
        serve,
        reg,
        sb,
        dir,
        image,
        pod_json,
    }
}

/// Write `handlers` as the file for `--runtime-handlers` in the sandbox's `cri` folder;
/// its path.
fn handlers_file(sb: &Sandbox, handlers: serde_json::Value) -> String {
    let dir = cri_dir(sb);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("handlers.json");
    std::fs::write(&file, handlers.to_string()).unwrap();
    file.display().to_string()
}

/// Run a pod from the setup's configuration with this `uid`; its ID.
fn pod(setup: &Setup, uid: &str) -> String {
    pod_with(setup, uid, |_| {}).0
}

/// Run a pod from the setup's configuration with this `uid`, changed by `edit`; its ID and
/// its configuration file (for `create`).
fn pod_with(
    setup: &Setup,
    uid: &str,
    edit: impl FnOnce(&mut serde_json::Value),
) -> (String, PathBuf) {
    pod_on(setup, "", uid, edit)
}

/// `pod_with` on the runtime handler `handler` ("" is podbag's default).
fn pod_on(
    setup: &Setup,
    handler: &str,
    uid: &str,
    edit: impl FnOnce(&mut serde_json::Value),
) -> (String, PathBuf) {
    let (out, file) = runp(setup, handler, uid, edit);
    (ok(&out), file)
}

/// `crictl runp` (with `--runtime handler` unless "") of the setup's pod configuration with
/// this `uid`, changed by `edit`: crictl's output and the configuration file.
fn runp(
    setup: &Setup,
    handler: &str,
    uid: &str,
    edit: impl FnOnce(&mut serde_json::Value),
) -> (Output, PathBuf) {
    let mut config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&setup.pod_json).unwrap()).unwrap();
    config["metadata"]["uid"] = uid.into();
    edit(&mut config);
    let file = setup.dir.join(format!("pod-{uid}.json"));
    std::fs::write(&file, config.to_string()).unwrap();
    let mut args = vec!["runp"];
    if !handler.is_empty() {
        args.extend(["--runtime", handler]);
    }
    args.push(file.to_str().unwrap());
    (crictl(&setup.serve.socket, &args), file)
}

/// `crictl create` of a container with `config` (its `metadata.name` names the file) in
/// `pod`, run from `pod_json`; crictl's output.
fn create(setup: &Setup, pod: &str, pod_json: &Path, config: serde_json::Value) -> Output {
    let name = config["metadata"]["name"].as_str().unwrap();
    let file = setup.dir.join(format!("ctr-{name}.json"));
    std::fs::write(&file, config.to_string()).unwrap();
    crictl(
        &setup.serve.socket,
        &[
            "create",
            pod,
            file.to_str().unwrap(),
            pod_json.to_str().unwrap(),
        ],
    )
}

/// Run a pod (`name`, `uid` "<name>-1") and a container in it with `linux` settings and
/// `command`: the pod and the container, or the error output of the step that failed.
fn run_container(
    setup: &Setup,
    name: &str,
    linux: serde_json::Value,
    command: &[&str],
) -> Result<(String, String), String> {
    let (pod, pod_json) = pod_with(setup, &format!("{name}-1"), |c| {
        c["metadata"]["name"] = name.into();
    });
    let step = |out: Output| {
        if out.status.success() {
            Ok(stdout(&out))
        } else {
            Err(format!("{}\n{}", stdout(&out), stderr(&out)))
        }
    };
    let ctr = step(create(
        setup,
        &pod,
        &pod_json,
        serde_json::json!({
            "metadata": {"name": "c"},
            "image": {"image": setup.image},
            "command": command,
            "linux": linux,
            "log_path": format!("{name}/0.log")
        }),
    ))?;
    step(crictl(&setup.serve.socket, &["start", &ctr]))?;
    Ok((pod, ctr))
}

/// Push and pull an image for image mounts: `data/hello.txt`, an executable
/// `data/run.sh`, and a link `link` to `/data`. Returns its reference.
fn volume_image(setup: &Setup) -> String {
    setup.reg.push(
        "test/vol",
        "v1",
        &TestImage {
            layers: vec![layer(&[
                TarEntry::file("data/hello.txt", b"hello\n"),
                TarEntry::File {
                    path: "data/run.sh".into(),
                    data: b"#!/bin/sh\necho ran\n".to_vec(),
                    mode: 0o755,
                    uid: 0,
                    gid: 0,
                },
                TarEntry::Symlink {
                    path: "link".into(),
                    target: "/data".into(),
                },
            ])],
            config: serde_json::json!({}),
        },
    );
    let vol = format!("{}/test/vol:v1", setup.reg.host);
    ok(&crictl(&setup.serve.socket, &["pull", &vol]));
    vol
}

/// Mounts the test made on the host, taken down (recursively, last first) when it ends.
struct HostMounts(Vec<PathBuf>);

impl Drop for HostMounts {
    fn drop(&mut self) {
        for path in self.0.iter().rev() {
            let _ = Command::new("sudo")
                .args(["-n", "umount", "-R"])
                .arg(path)
                .status();
        }
    }
}

impl HostMounts {
    /// Bind `path` onto itself with this propagation (`--make-shared`, `--make-private`).
    fn bind(&mut self, path: &Path, propagation: &str) {
        let sudo = |args: &[&str]| {
            let status = Command::new("sudo")
                .arg("-n")
                .args(args)
                .arg(path)
                .status()
                .unwrap();
            assert!(status.success(), "{args:?} {}", path.display());
        };
        std::fs::create_dir_all(path).unwrap();
        sudo(&["mount", "--bind", path.to_str().unwrap()]);
        self.0.push(path.to_path_buf());
        sudo(&["mount", propagation]);
    }
}

#[test]
fn crictl_runs_a_pod_and_its_container() {
    if !ready() {
        return;
    }
    let setup = start();
    let (socket, dir, image, pod_json) = (
        setup.serve.socket.clone(),
        setup.dir.clone(),
        setup.image.clone(),
        setup.pod_json.clone(),
    );
    let ctr_json = dir.join("ctr.json");
    std::fs::write(
        &ctr_json,
        serde_json::json!({
            "metadata": {"name": "c"},
            "image": {"image": image},
            "labels": {"kind": "worker"},
            "command": ["sh", "-c", "echo started; exec sleep 300"],
            "envs": [{"key": "GREETING", "value": "hello"}],
            "log_path": "c/0.log"
        })
        .to_string(),
    )
    .unwrap();
    let pod = pod(&setup, "t-1");
    let ctr = ok(&crictl(
        &socket,
        &[
            "create",
            &pod,
            ctr_json.to_str().unwrap(),
            pod_json.to_str().unwrap(),
        ],
    ));
    ok(&crictl(&socket, &["start", &ctr]));
    // A pod's label selects it, including an empty pod; container labels are independent.
    let mut empty_config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&pod_json).unwrap()).unwrap();
    empty_config["metadata"]["uid"] = "empty".into();
    empty_config["metadata"]["name"] = "empty".into();
    let empty_file = dir.join("empty.json");
    std::fs::write(&empty_file, empty_config.to_string()).unwrap();
    let empty = ok(&crictl(&socket, &["runp", empty_file.to_str().unwrap()]));
    let list: serde_json::Value = serde_json::from_str(&ok(&crictl(
        &socket,
        &["statsp", "--label", "tier=test", "-o", "json"],
    )))
    .unwrap();
    let pods = list["stats"].as_array().unwrap();
    assert_eq!(pods.len(), 2);
    let populated = pods.iter().find(|p| p["attributes"]["id"] == pod).unwrap();
    let members = populated["linux"]["containers"].as_array().unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0]["attributes"]["id"], ctr);
    let vacant = pods
        .iter()
        .find(|p| p["attributes"]["id"] == empty)
        .unwrap();
    assert!(
        vacant["linux"]["containers"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );
    for (label, expected) in [("kind=worker", 1), ("kind=other", 0)] {
        let stats: serde_json::Value = serde_json::from_str(&ok(&crictl(
            &socket,
            &["stats", "--pod", &pod, "--label", label, "-o", "json"],
        )))
        .unwrap();
        assert_eq!(stats["stats"].as_array().map_or(0, Vec::len), expected);
    }
    ok(&crictl(&socket, &["stopp", &empty]));
    ok(&crictl(&socket, &["rmp", &empty]));

    assert_eq!(
        ok(&crictl(
            &socket,
            &["exec", "-s", &ctr, "sh", "-c", "echo $GREETING"]
        )),
        "hello"
    );
    // Streamed: through the SPDY server.
    let streamed = crictl(&socket, &["exec", &ctr, "sh", "-c", "echo out; exit 3"]);
    assert_eq!(stdout(&streamed), "out");
    // crictl ends with 1 and names the code.
    assert!(
        stderr(&streamed).contains("command terminated with exit code 3"),
        "{}",
        stderr(&streamed)
    );
    let mut logs = String::new();
    for _ in 0..50 {
        logs = stdout(&crictl(&socket, &["logs", &ctr]));
        if logs.contains("started") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(logs, "started");
    let file = std::fs::read_to_string(dir.join("logs/c/0.log")).unwrap();
    assert!(file.contains(" stdout F started\n"), "{file}");
    assert!(ok(&crictl(&socket, &["inspect", &ctr])).contains("CONTAINER_RUNNING"));
    ok(&crictl(&socket, &["stop", "-t", "1", &ctr]));
    let inspect = ok(&crictl(&socket, &["inspect", &ctr]));
    assert!(inspect.contains("CONTAINER_EXITED"), "{inspect}");
    ok(&crictl(&socket, &["rm", &ctr]));
    ok(&crictl(&socket, &["stopp", &pod]));
    ok(&crictl(&socket, &["rmp", &pod]));
    assert_eq!(ok(&crictl(&socket, &["pods", "-q"])), "");
    // Stopping what is gone succeeds.
    ok(&crictl(&socket, &["stopp", &pod]));
    drop(setup);
}

/// `crictl` with the setup's socket, as a command to run on a terminal.
#[test]
fn crictl_sees_the_end_of_a_container_that_outlived_its_keeper() {
    if !ready() {
        return;
    }
    let setup = start();
    let socket = setup.serve.socket.clone();
    // A change of user takes the kernel's "end with the parent" setting from the process,
    // as a start under the default AppArmor profile does: it outlives a killed keeper.
    let (pod, _) = run_container(
        &setup,
        "left",
        serde_json::json!({}),
        &["su", "-s", "/bin/sh", "nobody", "-c", "exec sleep 300"],
    )
    .unwrap();
    let ctr = ok(&crictl(&socket, &["ps", "-q", "--pod", &pod]));
    let info: serde_json::Value =
        serde_json::from_str(&ok(&crictl(&socket, &["inspect", "-o", "json", &ctr]))).unwrap();
    let pid = info["info"]["pid"].as_u64().unwrap();
    let comm = || std::fs::read_to_string(format!("/proc/{pid}/comm"));
    assert!(wait_for(&|| comm().is_ok_and(|c| c.trim() == "sleep")));
    let killed = Command::new("sudo")
        .args(["-n", "pkill", "-KILL", "-f"])
        .arg(format!("[_]_keeper {}", setup.sb.runtime().display()))
        .status()
        .unwrap();
    assert!(killed.success());
    // The kubelet's next look ends what is left, and only then reports the exit: the
    // container it starts in the pod next meets nothing of the old one.
    assert!(wait_for(
        &|| ok(&crictl(&socket, &["inspect", &ctr])).contains("CONTAINER_EXITED")
    ));
    assert!(
        wait_for(&|| comm().is_err()),
        "the container outlived its keeper"
    );
    drop(setup);
}

fn crictl_command(socket: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new("sudo");
    cmd.args(["-n", "crictl", "--config", "/dev/null", "--timeout", "60s"])
        .arg(format!("--runtime-endpoint=unix://{socket}"))
        .arg(format!("--image-endpoint=unix://{socket}"))
        .args(args);
    cmd
}

/// Wait for `child` to end; its exit code. Killed and a panic after `timeout`.
fn wait_with_timeout(child: &mut Child, timeout: Duration) -> Option<i32> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            return st.code();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the command did not end within {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn crictl_attaches_to_a_terminal() {
    if !ready() {
        return;
    }
    let setup = start();
    let socket = setup.serve.socket.clone();
    let pod = pod(&setup, "a-1");
    let ctr_json = setup.dir.join("term.json");
    std::fs::write(
        &ctr_json,
        serde_json::json!({
            "metadata": {"name": "term"},
            "image": {"image": setup.image},
            "command": ["sh"],
            "stdin": true,
            "stdin_once": true,
            "tty": true,
            "log_path": "t/0.log"
        })
        .to_string(),
    )
    .unwrap();
    let ctr = ok(&crictl(
        &socket,
        &[
            "create",
            &pod,
            ctr_json.to_str().unwrap(),
            setup.pod_json.to_str().unwrap(),
        ],
    ));
    ok(&crictl(&socket, &["start", &ctr]));

    // Input, output and the terminal's size.
    let (mut child, mut term) =
        on_terminal(crictl_command(&socket, &["attach", "-it", &ctr]), 30, 100);
    term.write_all(b"\r").unwrap();
    read_until(&mut term, "# ", Duration::from_secs(10));
    term.write_all(b"echo hi-$((6*7))\r").unwrap();
    read_until(&mut term, "hi-42", Duration::from_secs(10));
    term.write_all(b"stty size\r").unwrap();
    read_until(&mut term, "30 100", Duration::from_secs(10));

    // Leaving keeps the container running.
    child.kill().unwrap();
    let _ = child.wait();
    drop(term);
    std::thread::sleep(Duration::from_secs(1));
    let inspect = ok(&crictl(&socket, &["inspect", &ctr]));
    assert!(inspect.contains("CONTAINER_RUNNING"), "{inspect}");

    // A new attach reaches the same terminal.
    let (mut child, mut term) =
        on_terminal(crictl_command(&socket, &["attach", "-it", &ctr]), 30, 100);
    term.write_all(b"echo back-$((6*7))\r").unwrap();
    read_until(&mut term, "back-42", Duration::from_secs(10));

    // Exec with a terminal still works.
    let (mut exec, mut exec_term) = on_terminal(
        crictl_command(&socket, &["exec", "-it", &ctr, "sh"]),
        30,
        100,
    );
    exec_term
        .write_all(b"stty size; echo exec-$((6*7))\r")
        .unwrap();
    let seen = read_until(&mut exec_term, "exec-42", Duration::from_secs(10));
    assert!(seen.contains("30 100"), "{seen:?}");
    exec_term.write_all(b"exit\r").unwrap();
    assert_eq!(
        wait_with_timeout(&mut exec, Duration::from_secs(10)),
        Some(0)
    );

    // The container ends while attached: the client ends normally.
    term.write_all(b"exit\r").unwrap();
    assert_eq!(
        wait_with_timeout(&mut child, Duration::from_secs(10)),
        Some(0)
    );
    let mut inspect = String::new();
    for _ in 0..50 {
        inspect = ok(&crictl(&socket, &["inspect", &ctr]));
        if inspect.contains("CONTAINER_EXITED") {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(inspect.contains("CONTAINER_EXITED"), "{inspect}");
    // The log has the session.
    let log = std::fs::read_to_string(setup.dir.join("logs/t/0.log")).unwrap();
    assert!(log.contains("hi-42"), "{log}");

    // A container that has ended: a clear error at once.
    let mut late = crictl_command(&socket, &["attach", "-it", &ctr]);
    late.stdin(Stdio::null());
    let started = Instant::now();
    let out = late.output().unwrap();
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(stderr(&out).contains("not running"), "{}", stderr(&out));
    drop(setup);
}

/// Percent-decode a gRPC `grpc-message` header/trailer value so CRIU
/// diagnostics (newlines, `%`, UTF-8) remain readable.
fn percent_decode_grpc_message(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            };
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn chmod_cri_socket(socket: &str) -> Result<(), String> {
    let opened = Command::new("sudo")
        .args(["-n", "chmod", "0666", socket])
        .status()
        .map_err(|err| format!("chmod {socket} failed: {err}"))?;
    if !opened.success() {
        return Err(format!("chmod {socket} exited with {opened}"));
    }
    Ok(())
}

/// Shared unary CRI gRPC transport over HTTP/2 on a Unix socket.
///
/// Reuses `podbag::cri::grpc::{frame, message}`, validates HTTP 200, requires
/// an explicit `grpc-status: 0` (percent-decoding `grpc-message` on failure),
/// and enforces an optional client deadline via `tokio::time::timeout` so an
/// elapsed deadline cancels and drops the HTTP/2 connection cleanly.
fn cri_call_unix(
    socket: &str,
    method: &str,
    request: &impl prost::Message,
    client_timeout: Option<Duration>,
) -> Result<Vec<u8>, String> {
    let body = podbag::cri::grpc::frame(&request.encode_to_vec());
    let path = format!("http://localhost/runtime.v1.{method}");
    let socket = socket.to_string();
    let method_name = method.to_string();
    let timeout_method = method_name.clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to build tokio runtime: {err}"))?;

    runtime.block_on(async move {
        let rpc = async move {
            struct AbortOnDrop(tokio::task::JoinHandle<()>);
            impl Drop for AbortOnDrop {
                fn drop(&mut self) {
                    self.0.abort();
                }
            }

            let io = tokio::net::UnixStream::connect(&socket)
                .await
                .map_err(|err| format!("connect {socket}: {err}"))?;
            let (client, connection) = h2::client::handshake(io)
                .await
                .map_err(|err| format!("h2 handshake: {err}"))?;
            let _conn_guard = AbortOnDrop(tokio::spawn(async move {
                let _ = connection.await;
            }));
            let mut client = client
                .ready()
                .await
                .map_err(|err| format!("h2 ready: {err}"))?;
            let call = http::Request::post(path)
                .header("content-type", "application/grpc")
                .header("te", "trailers")
                .body(())
                .map_err(|err| format!("build request: {err}"))?;
            let (response, mut send) = client
                .send_request(call, false)
                .map_err(|err| format!("send request: {err}"))?;
            send.send_data(bytes::Bytes::from(body), true)
                .map_err(|err| format!("send data: {err}"))?;
            let resp = response
                .await
                .map_err(|err| format!("await response: {err}"))?;
            let http_status = resp.status();
            let mut grpc_status = resp
                .headers()
                .get("grpc-status")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let mut grpc_message = resp
                .headers()
                .get("grpc-message")
                .and_then(|v| v.to_str().ok())
                .map(percent_decode_grpc_message);
            if http_status != http::StatusCode::OK {
                let detail = match (grpc_status.as_deref(), grpc_message.as_deref()) {
                    (Some(code), Some(msg)) if !msg.is_empty() => {
                        format!(" (gRPC status {code}: {msg})")
                    }
                    (Some(code), _) => format!(" (gRPC status {code})"),
                    (None, Some(msg)) if !msg.is_empty() => format!(": {msg}"),
                    _ => String::new(),
                };
                return Err(format!("HTTP {http_status} for {method_name}{detail}"));
            }
            let mut resp_body = resp.into_body();
            let mut reply = Vec::new();
            while let Some(chunk) = resp_body.data().await {
                let chunk = chunk.map_err(|err| format!("read response body: {err}"))?;
                let _ = resp_body.flow_control().release_capacity(chunk.len());
                reply.extend_from_slice(&chunk);
            }
            if let Some(trailers) = resp_body
                .trailers()
                .await
                .map_err(|err| format!("read trailers: {err}"))?
            {
                if let Some(v) = trailers.get("grpc-status").and_then(|v| v.to_str().ok()) {
                    grpc_status = Some(v.to_string());
                }
                if let Some(v) = trailers.get("grpc-message").and_then(|v| v.to_str().ok()) {
                    grpc_message = Some(percent_decode_grpc_message(v));
                }
            }
            match grpc_status.as_deref() {
                Some("0") => {
                    let payload = podbag::cri::grpc::message(&reply).map_err(|status| {
                        format!(
                            "invalid gRPC response message for {method_name}: {}",
                            status.message
                        )
                    })?;
                    Ok(payload.to_vec())
                }
                Some(code) => Err(format!(
                    "gRPC status {code}: {}",
                    grpc_message.unwrap_or_default()
                )),
                None => Err(format!("missing grpc-status for {method_name}")),
            }
        };

        match client_timeout {
            Some(limit) => tokio::time::timeout(limit, rpc).await.map_err(|_| {
                format!("client deadline ({limit:?}) exceeded for {timeout_method}")
            })?,
            None => rpc.await,
        }
    })
}

/// A unary CRI call on `socket` (gRPC over HTTP/2): the reply message. The socket is made
/// reachable for the test user first.
fn cri_call(socket: &str, method: &str, request: &impl prost::Message) -> Vec<u8> {
    chmod_cri_socket(socket).unwrap();
    cri_call_unix(socket, method, request, None)
        .unwrap_or_else(|err| panic!("CRI call {method} failed: {err}"))
}

/// Send `RuntimeService/CheckpointContainer` directly over gRPC with independent
/// server (`timeout_secs`) and client (`client_timeout`) deadlines. `crictl --timeout`
/// forwards the same value into `CheckpointContainerRequest.timeout`, which would extend
/// the server watchdog beyond the client deadline; calling the CRI RPC directly keeps the
/// two deadlines separate.
fn cri_checkpoint(
    socket: &str,
    ctr: &str,
    location: &str,
    server_timeout_secs: i64,
    client_timeout: Duration,
) -> Result<(), String> {
    use prost::Message;
    chmod_cri_socket(socket)?;
    let request = podbag::cri::pb::CheckpointContainerRequest {
        container_id: ctr.to_string(),
        location: location.to_string(),
        timeout: server_timeout_secs,
    };
    let payload = cri_call_unix(
        socket,
        "RuntimeService/CheckpointContainer",
        &request,
        Some(client_timeout),
    )
    .map_err(|err| {
        if err.starts_with("client deadline") {
            format!("{err} while waiting on server (server timeout {server_timeout_secs}s)")
        } else {
            err
        }
    })?;
    podbag::cri::pb::CheckpointContainerResponse::decode(&payload[..])
        .map_err(|err| format!("decode CheckpointContainerResponse: {err}"))?;
    Ok(())
}

/// The streaming URL for an exec in `ctr`: crictl dials its URLs at once, so the WebSocket
/// tests ask the CRI for one themselves.
fn exec_url(socket: &str, ctr: &str, cmd: &[&str], stdin: bool, tty: bool) -> String {
    use prost::Message;
    let request = podbag::cri::pb::ExecRequest {
        container_id: ctr.to_string(),
        cmd: cmd.iter().map(|c| c.to_string()).collect(),
        tty,
        stdin,
        stdout: true,
        stderr: !tty,
    };
    let reply = cri_call(socket, "RuntimeService/Exec", &request);
    podbag::cri::pb::ExecResponse::decode(&reply[..])
        .unwrap()
        .url
}

/// A WebSocket client of the streaming server: the upgrade, masked frames out, the
/// server's frames in. Binary protocols only: a message is its channel, then its data.
struct Ws(std::net::TcpStream);

impl Ws {
    /// Upgrade at `url`, offering `protocols`; the response head must be a 101.
    fn dial(url: &str, protocols: &[&str]) -> (Ws, String) {
        use std::io::Read;
        let (host, path) = url
            .strip_prefix("http://")
            .and_then(|u| u.split_once('/'))
            .unwrap();
        let mut conn = std::net::TcpStream::connect(host).unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let mut request = format!(
            "GET /{path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n"
        );
        for p in protocols {
            request.push_str(&format!("Sec-WebSocket-Protocol: {p}\r\n"));
        }
        request.push_str("\r\n");
        conn.write_all(request.as_bytes()).unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && conn.read(&mut byte).unwrap() == 1 {
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
        assert!(
            head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
            "{head}"
        );
        (Ws(conn), head)
    }

    fn send(&mut self, opcode: u8, payload: &[u8]) {
        let mask = [0x12, 0x34, 0x56, 0x78];
        let mut frame = vec![0x80 | opcode];
        match payload.len() {
            n @ 0..=125 => frame.push(0x80 | n as u8),
            n => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(n as u16).to_be_bytes());
            }
        }
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
        self.0.write_all(&frame).unwrap();
    }

    /// Data on a channel.
    fn put(&mut self, channel: u8, data: &[u8]) {
        let mut message = vec![channel];
        message.extend_from_slice(data);
        self.send(0x2, &message);
    }

    /// The server's next frame: its opcode and payload.
    fn frame(&mut self) -> (u8, Vec<u8>) {
        use std::io::Read;
        let mut head = [0u8; 2];
        self.0.read_exact(&mut head).unwrap();
        assert_eq!(head[1] & 0x80, 0, "server frames are not masked");
        let len = match head[1] {
            126 => {
                let mut b = [0u8; 2];
                self.0.read_exact(&mut b).unwrap();
                usize::from(u16::from_be_bytes(b))
            }
            127 => {
                let mut b = [0u8; 8];
                self.0.read_exact(&mut b).unwrap();
                usize::try_from(u64::from_be_bytes(b)).unwrap()
            }
            n => usize::from(n),
        };
        let mut payload = vec![0u8; len];
        self.0.read_exact(&mut payload).unwrap();
        (head[0] & 0x0f, payload)
    }

    /// The messages (channel and data) until the server's close frame.
    fn until_close(&mut self) -> Vec<(u8, Vec<u8>)> {
        let mut got = Vec::new();
        loop {
            match self.frame() {
                (0x8, _) => return got,
                (0x2, message) => got.push((message[0], message[1..].to_vec())),
                (opcode, _) => panic!("unexpected opcode {opcode}"),
            }
        }
    }

    /// Read until the data on `channel` holds `text`; that data.
    fn read_until(&mut self, channel: u8, text: &str) -> String {
        let mut seen = String::new();
        while !seen.contains(text) {
            let (opcode, message) = self.frame();
            assert_eq!(opcode, 0x2, "closed before {text:?}; saw {seen:?}");
            if message[0] == channel {
                seen.push_str(&String::from_utf8_lossy(&message[1..]));
            }
        }
        seen
    }
}

/// The data the messages carry on `channel`.
fn on_channel(messages: &[(u8, Vec<u8>)], channel: u8) -> String {
    let data: Vec<u8> = messages
        .iter()
        .filter(|(c, _)| *c == channel)
        .flat_map(|(_, d)| d.clone())
        .collect();
    String::from_utf8(data).unwrap()
}

/// Exec and attach over WebSocket: the API server passes on an upgrade it does not
/// translate to SPDY (the conformance test "should support remote command execution over
/// websockets" sends one), and the kubelet hands it to the streaming server as it is.
#[test]
fn crictl_execs_and_attaches_over_websocket() {
    if !ready() {
        return;
    }
    let setup = start();
    let socket = setup.serve.socket.clone();
    let (_pod, ctr) = run_container(
        &setup,
        "ws",
        serde_json::json!({}),
        &["sh", "-c", "exec sleep 300"],
    )
    .unwrap();
    let url = |cmd: &[&str], stdin: bool, tty: bool| exec_url(&socket, &ctr, cmd, stdin, tty);

    // The conformance test's flow: `channel.k8s.io`, binary frames; empty messages are
    // skipped, and any other message must be stdout's.
    let (mut ws, head) = Ws::dial(
        &url(&["echo", "remote execution test"], false, false),
        &["channel.k8s.io"],
    );
    assert!(
        head.contains("Sec-WebSocket-Protocol: channel.k8s.io\r\n"),
        "{head}"
    );
    let got = ws.until_close();
    assert_eq!(on_channel(&got, 1), "remote execution test\n");
    assert!(got.iter().all(|(c, d)| *c == 1 || d.is_empty()), "{got:?}");

    // v4: stdout, stderr, and the status with the exit code.
    let failing = ["sh", "-c", "echo out; echo err >&2; exit 3"];
    let (mut ws, _) = Ws::dial(&url(&failing, false, false), &["v4.channel.k8s.io"]);
    let got = ws.until_close();
    assert_eq!(on_channel(&got, 1), "out\n");
    assert_eq!(on_channel(&got, 2), "err\n");
    let status: serde_json::Value = serde_json::from_str(&on_channel(&got, 3)).unwrap();
    assert_eq!(status["status"], "Failure", "{status}");
    assert_eq!(status["reason"], "NonZeroExitCode", "{status}");
    assert_eq!(status["details"]["causes"][0]["message"], "3", "{status}");
    // `channel.k8s.io`: the error as text.
    let (mut ws, _) = Ws::dial(&url(&failing, false, false), &["channel.k8s.io"]);
    let got = ws.until_close();
    assert_eq!(on_channel(&got, 1), "out\n");
    let error = on_channel(&got, 3);
    assert!(
        error.contains("exit code 3") && !error.starts_with('{'),
        "{error}"
    );

    // Input: `cat` echoes it. Before v5, input ends with the connection.
    let (mut ws, _) = Ws::dial(&url(&["cat"], true, false), &["v4.channel.k8s.io"]);
    ws.put(0, b"echo me\n");
    ws.read_until(1, "echo me\n");
    ws.send(0x8, &1000u16.to_be_bytes());
    assert_eq!(ws.frame().0, 0x8);
    // v5 ends the input with [255, 0]: `cat` ends, and the status follows.
    let (mut ws, _) = Ws::dial(&url(&["cat"], true, false), &["v5.channel.k8s.io"]);
    ws.put(0, b"last\n");
    ws.put(255, &[0]);
    let got = ws.until_close();
    assert_eq!(on_channel(&got, 1), "last\n");
    assert_eq!(on_channel(&got, 3), r#"{"metadata":{},"status":"Success"}"#);

    // A terminal takes its size from channel 4.
    let sized = ["sh", "-c", "read line; stty size"];
    let (mut ws, _) = Ws::dial(&url(&sized, true, true), &["v5.channel.k8s.io"]);
    ws.put(4, br#"{"Width":100,"Height":40}"#);
    std::thread::sleep(Duration::from_millis(500));
    ws.put(0, b"go\r");
    let got = ws.until_close();
    assert!(on_channel(&got, 1).contains("40 100"), "{got:?}");
    assert_eq!(on_channel(&got, 3), r#"{"metadata":{},"status":"Success"}"#);

    // client-go's WebSocket client, through crictl.
    let streamed = crictl(
        &socket,
        &[
            "exec",
            "--transport",
            "websocket",
            &ctr,
            "sh",
            "-c",
            "echo out; exit 3",
        ],
    );
    assert_eq!(stdout(&streamed), "out");
    assert!(
        stderr(&streamed).contains("command terminated with exit code 3"),
        "{}",
        stderr(&streamed)
    );

    // Attach to a terminal: v5's end of input ends the session, and the container runs on.
    let (pod, pod_json) = pod_with(&setup, "wsa-1", |c| c["metadata"]["name"] = "wsa".into());
    let term = ok(&create(
        &setup,
        &pod,
        &pod_json,
        serde_json::json!({
            "metadata": {"name": "wsterm"},
            "image": {"image": setup.image},
            "command": ["sh"],
            "stdin": true,
            "tty": true,
            "log_path": "wsterm/0.log"
        }),
    ));
    ok(&crictl(&socket, &["start", &term]));
    let request = podbag::cri::pb::AttachRequest {
        container_id: term.clone(),
        stdin: true,
        tty: true,
        stdout: true,
        stderr: false,
    };
    let reply = cri_call(&socket, "RuntimeService/Attach", &request);
    let attach = <podbag::cri::pb::AttachResponse as prost::Message>::decode(&reply[..])
        .unwrap()
        .url;
    let (mut ws, _) = Ws::dial(&attach, &["v5.channel.k8s.io"]);
    ws.put(0, b"echo attached-$((6*7))\r");
    ws.read_until(1, "attached-42");
    ws.put(255, &[0]);
    ws.until_close();
    std::thread::sleep(Duration::from_secs(1));
    let inspect = ok(&crictl(&socket, &["inspect", &term]));
    assert!(inspect.contains("CONTAINER_RUNNING"), "{inspect}");
    drop(setup);
}

#[test]
fn crictl_bidirectional_mounts_reach_the_host() {
    if !ready() {
        return;
    }
    let sb = Sandbox::new();
    let dir = cri_dir(&sb);
    let (shared, private) = (dir.join("shared"), dir.join("private"));
    // Dropped after the setup: the server (and its containers) go first.
    let mut host = HostMounts(Vec::new());
    host.bind(&shared, "--make-shared");
    host.bind(&private, "--make-private");
    let setup = start_in(sb);
    let socket = setup.serve.socket.clone();
    let (pod, pod_json) = pod_with(&setup, "bidir-1", |c| {
        c["linux"]["security_context"]["privileged"] = true.into();
    });
    let start = |name: &str,
                 host_path: &Path,
                 propagation: u8,
                 privileged: bool,
                 command: &[&str]| {
        let id = ok(&create(
            &setup,
            &pod,
            &pod_json,
            serde_json::json!({
                "metadata": {"name": name},
                "image": {"image": setup.image},
                "command": command,
                "mounts": [{"container_path": "/data", "host_path": host_path, "propagation": propagation}],
                "linux": {"security_context": {"privileged": privileged}},
                "log_path": format!("{name}/0.log")
            }),
        ));
        (id.clone(), crictl(&socket, &["start", &id]))
    };
    let (reader, started) = start("reader", &shared, 1, false, &["sleep", "300"]);
    ok(&started);
    let (writer, started) = start(
        "writer",
        &shared,
        2,
        true,
        &[
            "sh",
            "-c",
            "mkdir -p /data/inner && mount -t tmpfs tmpfs /data/inner && echo hello >/data/inner/file && exec sleep 300",
        ],
    );
    ok(&started);

    let file = shared.join("inner/file");
    let mut seen = String::new();
    for _ in 0..50 {
        seen = std::fs::read_to_string(&file).unwrap_or_default();
        if seen == "hello\n" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(seen, "hello\n", "the host never saw the container's mount");
    assert_eq!(
        ok(&crictl(
            &socket,
            &["exec", "-s", &reader, "cat", "/data/inner/file"]
        )),
        "hello"
    );
    // No container's root (or anything else of its setup) reached the host.
    let data = setup.sb.data().display().to_string();
    let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
    let leaked: Vec<&str> = info
        .lines()
        .filter(|l| {
            l.contains(" - overlay ") && l.split(' ').nth(4).is_some_and(|p| p.starts_with(&data))
        })
        .collect();
    assert!(leaked.is_empty(), "{leaked:?}");

    let (_, started) = start("blocked", &private, 2, true, &["sleep", "300"]);
    assert!(!started.status.success());
    assert!(
        stderr(&started).contains("which is not shared"),
        "{}",
        stderr(&started)
    );

    ok(&crictl(&socket, &["stop", "-t", "1", &writer]));
    ok(&crictl(&socket, &["rm", &writer]));
    // The mount stays on the host, as with runc.
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hello\n");
    drop(setup);
    drop(host);
}

/// A host path that is not there becomes a folder (root's, mode 0755) when the container is
/// created, as with containerd: the kubelet makes none for a hostPath volume without a
/// type (kind's kindnet mounts `/var/run/nri` so). A file that is there stays a file.
#[test]
fn crictl_makes_a_missing_host_path() {
    use std::os::unix::fs::MetadataExt;
    if !ready() {
        return;
    }
    let setup = start();
    let socket = setup.serve.socket.clone();
    let (missing, file) = (setup.dir.join("not/there/yet"), setup.dir.join("file"));
    std::fs::write(&file, "kept\n").unwrap();
    let (pod, pod_json) = pod_with(&setup, "hostpath-1", |_| {});
    let ctr = ok(&create(
        &setup,
        &pod,
        &pod_json,
        serde_json::json!({
            "metadata": {"name": "c"},
            "image": {"image": setup.image},
            "command": ["sh", "-c", "cat /file >/data/out && exec sleep 300"],
            "mounts": [
                {"container_path": "/data", "host_path": missing},
                {"container_path": "/file", "host_path": file, "readonly": true}
            ],
            "log_path": "c/0.log"
        }),
    ));
    let made = std::fs::metadata(&missing).unwrap();
    assert!(made.is_dir());
    assert_eq!((made.uid(), made.mode() & 0o7777), (0, 0o755));
    ok(&crictl(&socket, &["start", &ctr]));
    let out = missing.join("out");
    let mut seen = String::new();
    for _ in 0..50 {
        seen = std::fs::read_to_string(&out).unwrap_or_default();
        if !seen.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        seen, "kept\n",
        "the container never wrote to the new folder"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept\n");
}

/// A Kubernetes image volume: an image mounted read-only and noexec, whole or a part
/// (a folder through a link, a file), and kept while a container uses it. With composefs
/// and with hard-link trees.
#[test]
fn crictl_mounts_an_image_read_only() {
    if !ready() {
        return;
    }
    for sb in [
        Sandbox::new(),
        Sandbox::with_env("PODBAG_IMAGE_MOUNT", "hardlink"),
    ] {
        let method = sb
            .env
            .iter()
            .find(|(k, _)| k == "PODBAG_IMAGE_MOUNT")
            .map_or("default", |(_, v)| v.as_str())
            .to_string();
        let setup = start_in(sb);
        let socket = setup.serve.socket.clone();
        let vol = volume_image(&setup);
        let pod = pod(&setup, "img-1");
        let make = |name: &str, mounts: serde_json::Value| {
            create(
                &setup,
                &pod,
                &setup.pod_json,
                serde_json::json!({
                    "metadata": {"name": name},
                    "image": {"image": setup.image},
                    "command": ["sleep", "300"],
                    "mounts": mounts,
                }),
            )
        };
        // A host path first: the kubelet sends mounts in the pod's order, mixed.
        let host = setup.dir.join("host");
        std::fs::create_dir_all(&host).unwrap();
        let ctr = ok(&make(
            "c",
            serde_json::json!([
                {"container_path": "/host", "host_path": host},
                {"container_path": "/img", "image": {"image": vol}},
                {"container_path": "/sub", "image": {"image": vol}, "image_sub_path": "link"},
                {"container_path": "/hello", "image": {"image": vol},
                    "image_sub_path": "data/hello.txt"},
            ]),
        ));
        ok(&crictl(&socket, &["start", &ctr]));
        let exec = |cmd: &str| stdout(&crictl(&socket, &["exec", "-s", &ctr, "sh", "-c", cmd]));
        for file in ["/img/data/hello.txt", "/sub/hello.txt", "/hello"] {
            assert_eq!(exec(&format!("cat {file}")), "hello", "{method}: {file}");
        }
        let touched = exec("touch /img/x 2>&1; echo rc=$?");
        assert!(
            touched.contains("Read-only file system"),
            "{method}: {touched}"
        );
        let ran = exec("/img/data/run.sh; echo rc=$?");
        assert!(ran.contains("rc=126"), "{method}: {ran}");
        let line = exec("grep ' /img ' /proc/mounts");
        assert!(
            line.contains("ro,") && line.contains("noexec"),
            "{method}: {line}"
        );

        let info: serde_json::Value =
            serde_json::from_str(&ok(&crictl(&socket, &["inspecti", "-o", "json", &vol]))).unwrap();
        let digest = info["status"]["id"].as_str().unwrap().to_string();
        let inspect = ok(&crictl(&socket, &["inspect", "-o", "json", &ctr]));
        let status: serde_json::Value = serde_json::from_str(&inspect).unwrap();
        // Each image mount names the digest of its own image.
        let refs: Vec<&str> = status["status"]["mounts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["image"].is_object())
            .map(|m| m["image"]["imageRef"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(refs, [digest.as_str(); 3], "{method}: {inspect}");

        let refused = crictl(&socket, &["rmi", &vol]);
        assert!(
            !refused.status.success(),
            "{method}: rmi of a mounted image"
        );
        assert!(stderr(&refused).contains("uses it"), "{}", stderr(&refused));

        ok(&crictl(&socket, &["stop", "-t", "1", &ctr]));
        ok(&crictl(&socket, &["rm", &ctr]));
        ok(&crictl(&socket, &["rmi", &vol]));
        let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        assert!(!mountinfo.contains("image-stage"), "{method}: {mountinfo}");

        ok(&crictl(&socket, &["pull", &vol]));
        let out = make(
            "m",
            serde_json::json!([
                {"container_path": "/x", "image": {"image": vol}, "image_sub_path": "missing"},
            ]),
        );
        assert!(!out.status.success(), "{method}: a missing sub path");
        assert!(stderr(&out).contains("missing"), "{}", stderr(&out));

        ok(&crictl(&socket, &["stopp", &pod]));
        ok(&crictl(&socket, &["rmp", &pod]));
        drop(setup);
    }
}

/// A Bidirectional bind and an image mount in one container: both work while it runs, and
/// a copy out of the stopped container (`docker cp`, through podbag's API) reads both.
#[test]
fn crictl_mixes_a_bidirectional_bind_and_an_image_mount() {
    if !ready() {
        return;
    }
    let sb = Sandbox::new();
    let shared = cri_dir(&sb).join("shared");
    // Dropped after the setup: the server (and its containers) go first.
    let mut host = HostMounts(Vec::new());
    host.bind(&shared, "--make-shared");
    std::fs::write(shared.join("top.txt"), "from the host\n").unwrap();
    let setup = start_in(sb);
    let socket = setup.serve.socket.clone();
    let vol = volume_image(&setup);
    let (pod, pod_json) = pod_with(&setup, "mixed-1", |c| {
        c["linux"]["security_context"]["privileged"] = true.into();
    });
    let ctr = ok(&create(
        &setup,
        &pod,
        &pod_json,
        serde_json::json!({
            "metadata": {"name": "mixed"},
            "image": {"image": setup.image},
            "command": [
                "sh",
                "-c",
                "mkdir -p /data/inner && mount -t tmpfs tmpfs /data/inner && echo hello >/data/inner/file && exec sleep 300",
            ],
            "mounts": [
                {"container_path": "/data", "host_path": shared, "propagation": 2},
                {"container_path": "/img", "image": {"image": vol}},
            ],
            "linux": {"security_context": {"privileged": true}},
        }),
    ));
    ok(&crictl(&socket, &["start", &ctr]));

    let file = shared.join("inner/file");
    let mut seen = String::new();
    for _ in 0..50 {
        seen = std::fs::read_to_string(&file).unwrap_or_default();
        if seen == "hello\n" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(seen, "hello\n", "the host never saw the container's mount");
    let exec = |cmd: &str| ok(&crictl(&socket, &["exec", "-s", &ctr, "sh", "-c", cmd]));
    assert_eq!(exec("cat /img/data/hello.txt"), "hello");
    assert_eq!(exec("cat /data/top.txt"), "from the host");
    let line = exec("grep ' /img ' /proc/mounts");
    assert!(line.contains("ro,") && line.contains("noexec"), "{line}");

    // A copy out of the stopped container mounts both again, without propagation.
    ok(&crictl(&socket, &["stop", "-t", "1", &ctr]));
    let api = common::api::Service::start(&setup.sb, &["--timeout", "0"]);
    for (path, text) in [
        ("/img/data/hello.txt", "hello\n"),
        ("/data/top.txt", "from the host\n"),
    ] {
        let (body, head) = common::api::curl(
            &api.socket,
            &[&format!("/containers/{ctr}/archive?path={path}")],
        );
        assert!(head.contains(" 200 "), "{path}: {head}\n{body}");
        assert!(body.contains(text), "{path}: {body:?}");
    }
    drop(api);
    ok(&crictl(&socket, &["rm", &ctr]));
    drop(setup);
    drop(host);
}

#[test]
fn crictl_applies_a_localhost_seccomp_profile() {
    if !ready() {
        return;
    }
    let setup = start();
    let (socket, dir) = (setup.serve.socket.clone(), setup.dir.clone());
    let deny_mkdir = dir.join("deny-mkdir.json");
    std::fs::write(
        &deny_mkdir,
        r#"{"defaultAction":"SCMP_ACT_ALLOW","syscalls":[{"names":["mkdir","mkdirat"],"action":"SCMP_ACT_ERRNO","errnoRet":1}]}"#,
    )
    .unwrap();
    let localhost = |path: &Path| serde_json::json!({"profile_type": 2, "localhost_ref": path.display().to_string()});
    let sleeper = ["sh", "-c", "mkdir /tmp/a 2>&1; exec sleep 300"];
    let (_, ctr) = run_container(
        &setup,
        "seccomp-a",
        serde_json::json!({"security_context": {"seccomp": localhost(&deny_mkdir)}}),
        &sleeper,
    )
    .unwrap();
    let mut logs = String::new();
    for _ in 0..50 {
        logs = stdout(&crictl(&socket, &["logs", &ctr]));
        if logs.contains("Operation not permitted") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(logs.contains("Operation not permitted"), "{logs}");
    let denied = crictl(&socket, &["exec", "-s", &ctr, "mkdir", "/tmp/b"]);
    assert!(!denied.status.success());
    assert!(
        format!("{}{}", stdout(&denied), stderr(&denied)).contains("Operation not permitted"),
        "{}",
        stderr(&denied)
    );
    ok(&crictl(&socket, &["exec", "-s", &ctr, "touch", "/tmp/c"]));
    // Streamed, and on a terminal (as `kubectl exec` and `kubectl exec -it` run them).
    let streamed = crictl(&socket, &["exec", &ctr, "mkdir", "/tmp/d"]);
    assert!(!streamed.status.success());
    assert!(
        format!("{}{}", stdout(&streamed), stderr(&streamed)).contains("Operation not permitted"),
        "{}",
        stderr(&streamed)
    );
    let (mut exec, mut term) = on_terminal(
        crictl_command(&socket, &["exec", "-it", &ctr, "sh"]),
        30,
        100,
    );
    term.write_all(b"mkdir /tmp/e || echo denied-$((6*7))\r")
        .unwrap();
    let seen = read_until(&mut term, "denied-42", Duration::from_secs(10));
    assert!(seen.contains("Operation not permitted"), "{seen:?}");
    term.write_all(b"exit\r").unwrap();
    assert_eq!(
        wait_with_timeout(&mut exec, Duration::from_secs(10)),
        Some(0)
    );

    // Without no_new_privs the profile applies before the user switch, as with runc.
    let deny_switch = dir.join("deny-switch.json");
    std::fs::write(
        &deny_switch,
        r#"{"defaultAction":"SCMP_ACT_ALLOW","syscalls":[{"names":["setresuid","setresgid","setgroups"],"action":"SCMP_ACT_ERRNO","errnoRet":1}]}"#,
    )
    .unwrap();
    let as_user = |no_new_privs: bool| {
        serde_json::json!({"security_context": {
            "seccomp": localhost(&deny_switch),
            "run_as_user": {"value": 1000},
            "no_new_privs": no_new_privs,
        }})
    };
    let err = run_container(&setup, "seccomp-b", as_user(false), &["sleep", "300"]).unwrap_err();
    assert!(
        err.contains("seccomp profile") && err.contains("setresuid"),
        "{err}"
    );
    run_container(&setup, "seccomp-c", as_user(true), &["sleep", "300"]).unwrap();

    let err = run_container(
        &setup,
        "seccomp-d",
        serde_json::json!({"security_context": {"seccomp": localhost(Path::new("/nonexistent.json"))}}),
        &["sleep", "300"],
    )
    .unwrap_err();
    assert!(err.contains("cannot read the seccomp profile"), "{err}");
    drop(setup);
}

#[test]
fn crictl_applies_apparmor_profiles() {
    if !ready() {
        return;
    }
    let enabled = std::fs::read_to_string("/sys/module/apparmor/parameters/enabled")
        .is_ok_and(|v| v.starts_with('Y'));
    if !enabled {
        eprintln!("skipped: AppArmor is off");
        return;
    }
    let setup = start();
    let (socket, dir) = (setup.serve.socket.clone(), setup.dir.clone());

    /// A loaded test profile, unloaded at the end, also on failure.
    struct Loaded(std::path::PathBuf);
    impl Drop for Loaded {
        fn drop(&mut self) {
            let _ = Command::new("sudo")
                .args(["-n", "apparmor_parser", "-R"])
                .arg(&self.0)
                .status();
        }
    }
    let file = dir.join("podbag-test-deny-tmp");
    std::fs::write(
        &file,
        "profile podbag-test-deny-tmp flags=(attach_disconnected) {\n  file,\n  signal,\n  \
         capability,\n  network,\n  umount,\n  deny /tmp/** w,\n}\n",
    )
    .unwrap();
    let loaded = Command::new("sudo")
        .args(["-n", "apparmor_parser", "-r"])
        .arg(&file)
        .status()
        .unwrap();
    assert!(loaded.success());
    let _loaded = Loaded(file);

    let looping = [
        "sh",
        "-c",
        "trap \"exit 0\" TERM; while :; do sleep 1; done",
    ];
    let apparmor = |t: i32, r: &str| serde_json::json!({"security_context": {"apparmor": {"profile_type": t, "localhost_ref": r}}});
    let label = |ctr: &str, file: &str| ok(&crictl(&socket, &["exec", "-s", ctr, "cat", file]));
    // Without a profile of its own, a container keeps podbag's label: `unconfined`, or a
    // profile in unconfined mode (`podbag-dev (unconfined)` in the test VM).
    let unconfined = |l: String| l == "unconfined" || l.ends_with(" (unconfined)");
    let stops_at_once = |ctr: &str| {
        let start = std::time::Instant::now();
        ok(&crictl(&socket, &["stop", "-t", "20", ctr]));
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    };

    let (_, ctr) = run_container(&setup, "aa-default", serde_json::json!({}), &looping).unwrap();
    assert_eq!(
        label(&ctr, "/proc/1/attr/current"),
        "podbag-default (enforce)"
    );
    assert_eq!(
        label(&ctr, "/proc/self/attr/current"),
        "podbag-default (enforce)"
    );
    stops_at_once(&ctr);

    let (_, ctr) = run_container(
        &setup,
        "aa-local",
        apparmor(2, "podbag-test-deny-tmp"),
        &looping,
    )
    .unwrap();
    let denied = crictl(&socket, &["exec", "-s", &ctr, "touch", "/tmp/x"]);
    assert!(!denied.status.success());
    assert!(
        format!("{}{}", stdout(&denied), stderr(&denied)).contains("Permission denied"),
        "{}",
        stderr(&denied)
    );
    stops_at_once(&ctr);

    let (_, ctr) = run_container(&setup, "aa-none", apparmor(1, ""), &looping).unwrap();
    assert!(unconfined(label(&ctr, "/proc/1/attr/current")));

    // Privileged containers run without AppArmor unless they name a profile.
    let (_, ctr) = run_container(
        &setup,
        "aa-privileged",
        serde_json::json!({"security_context": {"privileged": true}}),
        &looping,
    )
    .unwrap();
    assert!(unconfined(label(&ctr, "/proc/1/attr/current")));

    let err = run_container(
        &setup,
        "aa-missing",
        apparmor(2, "podbag-test-missing"),
        &looping,
    )
    .unwrap_err();
    assert!(err.contains("is not loaded"), "{err}");
    drop(setup);
}

#[test]
fn crictl_picks_a_runtime_handler_per_pod() {
    if !ready() {
        return;
    }
    let sb = Sandbox::new();
    let file = handlers_file(
        &sb,
        serde_json::json!({"handlers": [{"name": "alias", "kind": "podbag"}]}),
    );
    let setup = start_with(sb, &["--runtime-handlers", &file]);
    let socket = setup.serve.socket.clone();
    let info: serde_json::Value =
        serde_json::from_str(&ok(&crictl(&socket, &["info", "-o", "json"]))).unwrap();
    let names: Vec<&str> = info["runtimeHandlers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["name"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(names, ["", "alias"]);
    let (pod, _) = pod_on(&setup, "alias", "a-1", |c| {
        c["metadata"]["name"] = "a".into();
    });
    let status: serde_json::Value =
        serde_json::from_str(&ok(&crictl(&socket, &["inspectp", &pod]))).unwrap();
    assert_eq!(status["status"]["runtimeHandler"], "alias");
    // Read by field: crictl's protojson output varies its spaces from build to build.
    let listed: serde_json::Value =
        serde_json::from_str(&ok(&crictl(&socket, &["pods", "-o", "json"]))).unwrap();
    let handlers: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["runtimeHandler"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(handlers, ["alias"], "{listed}");
    let (refused, _) = runp(&setup, "nope", "b-1", |c| {
        c["metadata"]["name"] = "b".into();
    });
    assert!(!refused.status.success());
    let why = stderr(&refused);
    assert!(
        why.contains("no runtime handler") && why.contains("nope"),
        "{why}"
    );
    drop(setup);
}

/// End `podbag cri serve` at once, as a crash does: its pods and containers stay as they
/// are. Then, after `between`, start it again on the same socket.
fn serve_again(setup: &mut Setup, extra: &[&str], between: impl FnOnce()) {
    let socket = setup.serve.socket.clone();
    let _ = Command::new("sudo")
        .args(["-n", "pkill", "-KILL", "-f"])
        .arg(format!("cri serve --socket {socket}"))
        .status();
    let _ = setup.serve.child.wait();
    between();
    setup.serve.child = setup
        .sb
        .podbag()
        .args(["cri", "serve", "--socket", &socket, "--cni-conf-dir"])
        .arg(setup.dir.join("net.d"))
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert!(wait_for(&|| crictl(&socket, &["version"]).status.success()));
}

#[test]
fn crictl_reports_a_pod_lost_in_a_reboot_as_not_ready() {
    if !ready() {
        return;
    }
    let mut setup = start_userns(Sandbox::new(), &[]);
    let socket = setup.serve.socket.clone();
    // A network plugin that writes down each call and the namespace it names.
    let calls = setup.dir.join("cni.log");
    std::fs::write(
        setup.dir.join("bin/fake"),
        format!(
            "#!/bin/sh\ncat >/dev/null\necho \"$CNI_COMMAND [$CNI_NETNS]\" >>{}\n[ \"$CNI_COMMAND\" = ADD ] && echo '{{\"cniVersion\":\"1.0.0\",\"ips\":[{{\"address\":\"10.88.7.2/24\"}}]}}'\nexit 0\n",
            calls.display()
        ),
    )
    .unwrap();
    let own = |c: &mut serde_json::Value, attempt: u32| {
        c["metadata"]["name"] = "lost".into();
        c["metadata"]["attempt"] = attempt.into();
        c["linux"]["security_context"]["namespace_options"] =
            serde_json::json!({"network": 0, "pid": 1, "ipc": 0});
    };
    let image = setup.image.clone();
    let sleeper = |name: &str, attempt: u32| {
        serde_json::json!({
            "metadata": {"name": name, "attempt": attempt},
            "image": {"image": image},
            "command": ["sleep", "300"],
            "log_path": format!("lost/{name}-{attempt}.log")
        })
    };
    let (pod, pod_json) = pod_with(&setup, "lost-1", |c| own(c, 0));
    let ctr = ok(&create(&setup, &pod, &pod_json, sleeper("c", 0)));
    ok(&crictl(&socket, &["start", &ctr]));
    let info: serde_json::Value =
        serde_json::from_str(&ok(&crictl(&socket, &["inspect", "-o", "json", &ctr]))).unwrap();
    let pid = info["info"]["pid"].as_u64().unwrap();
    let state = |pod: &str| {
        let status: serde_json::Value =
            serde_json::from_str(&ok(&crictl(&socket, &["inspectp", pod]))).unwrap();
        status["status"]["state"].as_str().unwrap_or("").to_string()
    };
    // Two more kinds of pod: one on the host's network, and, where the kernel has them
    // for pods, one in a user namespace of its own.
    let on_host = pod_with(&setup, "host-1", |c| c["metadata"]["name"] = "host".into()).0;
    let (in_userns, _) = runp_userns(&setup, "", "userns", 1);
    let in_userns = in_userns.status.success().then(|| stdout(&in_userns));
    let others: Vec<&String> = [Some(&on_host), in_userns.as_ref()]
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(state(&pod), "SANDBOX_READY");

    // A crash of the server alone takes nothing from the pods.
    let bin = setup.dir.join("bin").display().to_string();
    let extra = ["--cni-bin-dir", bin.as_str()];
    serve_again(&mut setup, &extra, || {});
    assert_eq!(state(&pod), "SANDBOX_READY");
    assert!(ok(&crictl(&socket, &["inspect", &ctr])).contains("CONTAINER_RUNNING"));
    for other in &others {
        assert_eq!(state(other), "SANDBOX_READY");
    }

    // What a reboot takes: every process, and the runtime folder with the namespaces the
    // pods held. The records of the pods and the container stay on the disk.
    let run = setup.sb.runtime().display().to_string();
    serve_again(&mut setup, &extra, || {
        let reboot = format!(
            "pkill -KILL -f '[_]_keeper {run}'; kill -KILL {pid}; \
             for held in {run}/cri/ns/*/*; do umount -l \"$held\"; done; \
             rm -rf {run}/cri/ns"
        );
        let done = Command::new("sudo")
            .args(["-n", "sh", "-c", &reboot])
            .status()
            .unwrap();
        assert!(done.success());
    });
    assert_eq!(state(&pod), "SANDBOX_NOTREADY");
    assert!(wait_for(
        &|| ok(&crictl(&socket, &["inspect", &ctr])).contains("CONTAINER_EXITED")
    ));
    assert_eq!(
        ok(&crictl(&socket, &["pods", "-q", "--state", "ready"])),
        ""
    );
    for other in &others {
        assert_eq!(state(other), "SANDBOX_NOTREADY");
        ok(&crictl(&socket, &["stopp", other]));
        ok(&crictl(&socket, &["rmp", other]));
    }
    // No container starts in it.
    let refused = create(&setup, &pod, &pod_json, sleeper("d", 0));
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("is not ready"),
        "{}",
        stderr(&refused)
    );

    // The kubelet stops it, runs the pod and its container again (the next attempt of
    // each), and removes the old one. The network plugins are told that the namespace is
    // gone ("").
    ok(&crictl(&socket, &["stopp", &pod]));
    let seen = std::fs::read_to_string(&calls).unwrap();
    assert!(seen.ends_with("DEL []\n"), "{seen}");
    let (again, again_json) = pod_with(&setup, "lost-1", |c| own(c, 1));
    let ctr = ok(&create(&setup, &again, &again_json, sleeper("c", 1)));
    ok(&crictl(&socket, &["start", &ctr]));
    assert!(ok(&crictl(&socket, &["inspect", &ctr])).contains("CONTAINER_RUNNING"));
    ok(&crictl(&socket, &["rmp", &pod]));
    assert_eq!(state(&again), "SANDBOX_READY");
    drop(setup);
}

/// The packaged runc (Ubuntu's is in /usr/sbin); another one in PATH only as a fallback.
fn runc() -> Option<String> {
    if let Ok(path) = std::env::var("PODBAG_TEST_RUNC") {
        return Some(path);
    }
    for path in ["/usr/sbin/runc", "/usr/bin/runc"] {
        if std::path::Path::new(path).exists() {
            return Some(path.to_string());
        }
    }
    let out = Command::new("which").arg("runc").output().ok()?;
    let path = stdout(&out);
    (out.status.success() && path.starts_with('/')).then_some(path)
}

/// `start_with` in `sb` with two OCI handlers: `runc` (runc behind a wrapper that logs each
/// call to the returned file: proof of what went through the runtime) and `broken`
/// (`/bin/false`). Also runc's path. None (and a note) without runc.
fn start_oci(sb: Sandbox) -> Option<(Setup, String, PathBuf)> {
    let Some(runc) = runc() else {
        eprintln!("skipped: runc is not installed");
        return None;
    };
    let dir = cri_dir(&sb);
    std::fs::create_dir_all(&dir).unwrap();
    let calls = dir.join("runc-calls.log");
    let wrapper = dir.join("runc-logged");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\necho \"$*\" >> {}\nexec {runc} \"$@\"\n",
            calls.display()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let file = handlers_file(
        &sb,
        serde_json::json!({"handlers": [
            {"name": "runc", "kind": "oci", "path": wrapper},
            {"name": "broken", "kind": "oci", "path": "/bin/false"}
        ]}),
    );
    let setup = start_with(sb, &["--runtime-handlers", &file]);
    Some((setup, runc, calls))
}

/// A container configuration on the setup's image (`GREETING=hello` in its environment).
fn oci_ctr(image: &str, name: &str, command: &[&str], tty: bool) -> serde_json::Value {
    serde_json::json!({
        "metadata": {"name": name},
        "image": {"image": image},
        "command": command,
        "envs": [{"key": "GREETING", "value": "hello"}],
        "log_path": format!("{name}/0.log"),
        "tty": tty
    })
}

fn mounted(id: &str) -> bool {
    std::fs::read_to_string("/proc/self/mountinfo")
        .unwrap()
        .lines()
        .any(|l| l.contains(id))
}

fn parent_cmdline(pid: &str) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(") ")?;
    let ppid = fields.split_whitespace().nth(1)?;
    std::fs::read_to_string(format!("/proc/{ppid}/cmdline")).ok()
}

/// Wait up to 10 s for `what`.
fn wait_for(what: &dyn Fn() -> bool) -> bool {
    for _ in 0..100 {
        if what() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

#[test]
fn crictl_runs_containers_with_an_oci_runtime() {
    if !ready() {
        return;
    }
    let Some((setup, runc, calls)) = start_oci(Sandbox::new()) else {
        return;
    };
    let (socket, dir, image) = (
        setup.serve.socket.clone(),
        setup.dir.clone(),
        setup.image.clone(),
    );
    let cri = |args: &[&str]| crictl(&socket, args);
    let inspect = |ctr: &str| -> serde_json::Value {
        serde_json::from_str(&ok(&cri(&["inspect", "-o", "json", ctr]))).unwrap()
    };
    let runc_list = |root: &str| {
        ok(&Command::new("sudo")
            .args(["-n", &runc, "--root", root, "list", "-q"])
            .output()
            .unwrap())
    };
    let new_ctr = |pod: &str, pod_json: &Path, config: serde_json::Value| {
        ok(&create(&setup, pod, pod_json, config))
    };

    // 1. A pod on runc, and a container that runs.
    let (pod, pod_json) = pod_on(&setup, "runc", "oci-1", |c| {
        c["metadata"]["name"] = "oci".into();
    });
    let first = new_ctr(
        &pod,
        &pod_json,
        oci_ctr(
            &image,
            "first",
            &[
                "sh",
                "-c",
                "trap 'exit 143' TERM; echo started; sleep 300 & wait",
            ],
            false,
        ),
    );
    ok(&cri(&["start", &first]));

    // 2. The runtime made it; the keeper is its parent.
    let info = inspect(&first);
    assert_eq!(info["info"]["config"]["oci"]["handler"], "runc", "{info}");
    let pid = info["info"]["pid"].as_u64().unwrap();
    assert!(pid > 0);
    let parent = parent_cmdline(&pid.to_string()).expect("the container has a parent");
    assert!(parent.contains("__keeper"), "{parent:?}");

    // 3. The runtime knows it.
    let root = info["info"]["config"]["oci"]["root"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(runc_list(&root).contains(&first), "{}", runc_list(&root));

    // 4. Its output reaches the logs.
    wait_for(&|| stdout(&cri(&["logs", &first])).contains("started"));
    let logs = stdout(&cri(&["logs", &first]));
    assert_eq!(logs, "started");
    let log_file = std::fs::read_to_string(dir.join("logs/first/0.log")).unwrap();
    assert!(log_file.contains(" stdout F started\n"), "{log_file}");

    // 5. Its root is mounted on the host while it runs.
    assert!(mounted(&first));

    // Exec: direct, streamed, with a timeout, and under the exec helper.
    assert_eq!(
        ok(&cri(&["exec", "-s", &first, "sh", "-c", "echo $GREETING"])),
        "hello"
    );
    let streamed = cri(&["exec", &first, "sh", "-c", "echo out; exit 3"]);
    assert_eq!(stdout(&streamed), "out");
    assert!(
        stderr(&streamed).contains("command terminated with exit code 3"),
        "{}",
        stderr(&streamed)
    );
    let late = cri(&["exec", "-s", "--timeout", "1", &first, "sleep", "47"]);
    assert!(!late.status.success());
    assert!(
        stderr(&late).contains("timed out") || stderr(&late).contains("DeadlineExceeded"),
        "{}",
        stderr(&late)
    );
    std::thread::sleep(std::time::Duration::from_secs(1));
    let left = Command::new("pgrep")
        .args(["-f", "sleep 47"])
        .output()
        .unwrap();
    assert_eq!(stdout(&left), "", "the timed-out command still runs");
    let slow = {
        let socket = socket.clone();
        let first = first.clone();
        std::thread::spawn(move || crictl(&socket, &["exec", "-s", &first, "sleep", "5"]))
    };
    // runc starts the process before the exec helper adopts it.
    let helper = format!("\0__exec\0{first}\0");
    let adopted = wait_for(&|| {
        let found = Command::new("pgrep")
            .args(["-xf", "sleep 5"])
            .output()
            .unwrap();
        stdout(&found)
            .lines()
            .filter_map(parent_cmdline)
            .any(|parent| parent.contains(&helper))
    });
    ok(&slow.join().unwrap());
    assert!(adopted, "the exec helper of {first} did not adopt sleep 5");

    // Resources: an update through the runtime; statistics from its cgroup.
    ok(&cri(&["update", "--memory", "67108864", &first]));
    let cgroup = inspect(&first)["info"]["cgroup"]
        .as_str()
        .unwrap()
        .to_string();
    let max = std::fs::read_to_string(format!("{cgroup}/memory.max")).unwrap();
    assert_eq!(max.trim(), "67108864");
    let stats: serde_json::Value =
        serde_json::from_str(&ok(&cri(&["stats", "-o", "json", "--id", &first]))).unwrap();
    let working_set = &stats["stats"][0]["memory"]["workingSetBytes"]["value"];
    assert!(
        working_set
            .as_str()
            .map_or(working_set.as_u64(), |s| s.parse().ok())
            > Some(0),
        "{stats}"
    );

    // 6. A container that ends at once: its code arrives.
    let quick = new_ctr(
        &pod,
        &pod_json,
        oci_ctr(&image, "quick", &["sh", "-c", "exit 7"], false),
    );
    ok(&cri(&["start", &quick]));
    assert!(
        wait_for(&|| {
            let s = inspect(&quick);
            s["status"]["state"] == "CONTAINER_EXITED" && s["status"]["exitCode"] == 7
        }),
        "{}",
        inspect(&quick)
    );

    // 7. A terminal.
    let tty = new_ctr(
        &pod,
        &pod_json,
        oci_ctr(&image, "tty", &["sh", "-c", "tty; exec sleep 300"], true),
    );
    ok(&cri(&["start", &tty]));
    assert!(
        wait_for(&|| stdout(&cri(&["logs", &tty])).contains("/dev/pts/0")),
        "{}",
        stdout(&cri(&["logs", &tty]))
    );

    // The runtime's processes start with no signal blocked or ignored (the keeper ignores
    // some, the exec helper blocks some).
    let signals = |status: &str| -> Vec<String> {
        status
            .lines()
            .filter(|l| l.starts_with("SigBlk:") || l.starts_with("SigIgn:"))
            .map(str::to_string)
            .collect()
    };
    let clean = ["SigBlk:\t0000000000000000", "SigIgn:\t0000000000000000"];
    let init = ok(&cri(&["exec", "-s", &tty, "cat", "/proc/1/status"]));
    assert_eq!(signals(&init), clean, "{init}");
    let own = ok(&cri(&["exec", "-s", &tty, "cat", "/proc/self/status"]));
    assert_eq!(signals(&own), clean, "{own}");

    // 8. Stop (the signal goes through the runtime) and removal.
    ok(&cri(&["stop", "-t", "5", &first]));
    let stopped = inspect(&first);
    assert_eq!(stopped["status"]["state"], "CONTAINER_EXITED", "{stopped}");
    assert_eq!(stopped["status"]["exitCode"], 143, "{stopped}");
    ok(&cri(&["rm", &first]));
    assert!(!runc_list(&root).contains(&first));
    assert!(!mounted(&first));

    // RuntimeDefault seccomp: the runtime loads podbag's profile; without it, no filter.
    let mut filtered = oci_ctr(&image, "filtered", &["sleep", "300"], false);
    filtered["linux"] = serde_json::json!({"security_context": {"seccomp": {"profile_type": 0}}});
    let filtered = new_ctr(&pod, &pod_json, filtered);
    ok(&cri(&["start", &filtered]));
    let status = ok(&cri(&["exec", "-s", &filtered, "cat", "/proc/1/status"]));
    assert!(status.contains("Seccomp:\t2\n"), "{status}");
    let unfiltered = ok(&cri(&["exec", "-s", &tty, "cat", "/proc/1/status"]));
    assert!(unfiltered.contains("Seccomp:\t0\n"), "{unfiltered}");
    let unshare = cri(&["exec", "-s", &filtered, "unshare", "-n", "true"]);
    assert!(!unshare.status.success());
    let why = format!("{}{}", stdout(&unshare), stderr(&unshare));
    assert!(why.contains("Operation not permitted"), "{why}");

    // 9. A pod that shares one PID namespace: its containers join it.
    let (shared, shared_json) = pod_on(&setup, "runc", "shared-1", |c| {
        c["metadata"]["name"] = "shared".into();
        c["linux"]["security_context"]["namespace_options"]["pid"] = 0.into();
    });
    let member = new_ctr(
        &shared,
        &shared_json,
        oci_ctr(&image, "member", &["sleep", "300"], false),
    );
    ok(&cri(&["start", &member]));
    let one = ok(&cri(&["exec", "-s", &member, "cat", "/proc/1/cmdline"]));
    assert!(one.contains("__pause"), "{one:?}");

    // 10. A runtime that fails: the start fails and names it; nothing stays mounted.
    let (broken_pod, broken_json) = pod_on(&setup, "broken", "broken-1", |c| {
        c["metadata"]["name"] = "broken".into();
    });
    let doomed = new_ctr(
        &broken_pod,
        &broken_json,
        oci_ctr(&image, "doomed", &["true"], false),
    );
    let failed = cri(&["start", &doomed]);
    assert!(!failed.status.success());
    assert!(stderr(&failed).contains("broken"), "{}", stderr(&failed));
    let status = inspect(&doomed);
    assert_eq!(status["status"]["reason"], "StartError", "{status}");
    assert!(!mounted(&doomed));

    // 11. Removing every pod leaves the runtime nothing. (The server goes first; the
    // sandbox, with the call log, stays to the end.)
    let Setup { serve, .. } = setup;
    drop(serve);
    assert_eq!(runc_list(&root), "");
    assert!(!mounted(&tty) && !mounted(&member));

    // Every step went through runc: start, signals, exec, updates and removal.
    let log = std::fs::read_to_string(&calls).unwrap();
    let missing: Vec<&str> = [
        "create --bundle",
        "start ",
        "kill ",
        "exec --detach",
        "update --resources",
        "delete --force",
    ]
    .into_iter()
    .filter(|call| {
        !log.lines()
            .any(|l| l.contains(&format!("--log-format json {call}")))
    })
    .collect();
    assert!(missing.is_empty(), "runc never ran {missing:?}:\n{log}");
}

/// An OCI runtime's containers with the other features: a Localhost seccomp profile,
/// AppArmor profiles, a Bidirectional mount, an image volume, and attach to a terminal.
#[test]
fn crictl_runs_oci_containers_with_profiles_mounts_and_a_terminal() {
    if !ready() {
        return;
    }
    let sb = Sandbox::new();
    let dir = cri_dir(&sb);
    let (shared, private) = (dir.join("shared"), dir.join("private"));
    // Dropped after the setup: the server (and its containers) go first.
    let mut host = HostMounts(Vec::new());
    host.bind(&shared, "--make-shared");
    host.bind(&private, "--make-private");
    let Some((setup, _, calls)) = start_oci(sb) else {
        return;
    };
    let socket = setup.serve.socket.clone();
    let cri = |args: &[&str]| crictl(&socket, args);
    let vol = volume_image(&setup);
    let (pod, pod_json) = pod_on(&setup, "runc", "mix-1", |c| {
        c["metadata"]["name"] = "mix".into();
        c["linux"]["security_context"]["privileged"] = true.into();
    });
    let looping = [
        "sh",
        "-c",
        "trap \"exit 0\" TERM; while :; do sleep 1; done",
    ];
    // A container with `extra` settings: its ID, or the error output of the failed step.
    let run = |name: &str, command: &[&str], extra: serde_json::Value| {
        let mut config = oci_ctr(&setup.image, name, command, false);
        for (key, value) in extra.as_object().unwrap() {
            config[key] = value.clone();
        }
        let out = create(&setup, &pod, &pod_json, config);
        if !out.status.success() {
            return Err(stderr(&out));
        }
        let id = stdout(&out);
        let out = cri(&["start", &id]);
        if !out.status.success() {
            return Err(stderr(&out));
        }
        Ok(id)
    };
    let exec = |ctr: &str, cmd: &str| {
        let out = cri(&["exec", "-s", ctr, "sh", "-c", cmd]);
        format!("{}{}", stdout(&out), stderr(&out))
    };

    // A Localhost seccomp profile: the runtime gets it; mkdir is refused, in the
    // container's first process and in an exec.
    let deny_mkdir = dir.join("deny-mkdir.json");
    std::fs::write(
        &deny_mkdir,
        r#"{"defaultAction":"SCMP_ACT_ALLOW","syscalls":[{"names":["mkdir","mkdirat"],"action":"SCMP_ACT_ERRNO","errnoRet":1}]}"#,
    )
    .unwrap();
    let profiled = run(
        "seccomp",
        &["sh", "-c", "mkdir /tmp/a 2>&1; exec sleep 300"],
        serde_json::json!({"linux": {"security_context": {"seccomp":
            {"profile_type": 2, "localhost_ref": deny_mkdir.display().to_string()}}}}),
    )
    .unwrap();
    assert!(
        wait_for(&|| stdout(&cri(&["logs", &profiled])).contains("Operation not permitted")),
        "{}",
        stdout(&cri(&["logs", &profiled]))
    );
    let denied = exec(&profiled, "mkdir /tmp/b; echo rc=$?");
    assert!(
        denied.contains("Operation not permitted") && denied.contains("rc=1"),
        "{denied}"
    );
    assert_eq!(exec(&profiled, "touch /tmp/c; echo rc=$?"), "rc=0");
    let status = exec(&profiled, "cat /proc/1/status");
    assert!(status.contains("Seccomp:\t2\n"), "{status}");

    // AppArmor (where it is on): RuntimeDefault is podbag's profile, Localhost a loaded one;
    // the container's first process and its execs run under it.
    let apparmor = std::fs::read_to_string("/sys/module/apparmor/parameters/enabled")
        .is_ok_and(|v| v.starts_with('Y'));
    if apparmor {
        /// A loaded test profile, unloaded at the end, also on failure.
        struct Loaded(PathBuf);
        impl Drop for Loaded {
            fn drop(&mut self) {
                let _ = Command::new("sudo")
                    .args(["-n", "apparmor_parser", "-R"])
                    .arg(&self.0)
                    .status();
            }
        }
        let file = dir.join("podbag-test-oci-deny-tmp");
        std::fs::write(
            &file,
            "profile podbag-test-oci-deny-tmp flags=(attach_disconnected) {\n  file,\n  signal,\n  \
             capability,\n  network,\n  umount,\n  deny /tmp/** w,\n}\n",
        )
        .unwrap();
        let loaded = Command::new("sudo")
            .args(["-n", "apparmor_parser", "-r"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(loaded.success());
        let _loaded = Loaded(file);
        let profile = |t: i32, r: &str| {
            serde_json::json!({"linux": {"security_context": {"apparmor":
                {"profile_type": t, "localhost_ref": r}}}})
        };
        let default = run("aa-default", &looping, profile(0, "")).unwrap();
        assert_eq!(
            exec(&default, "cat /proc/1/attr/current"),
            "podbag-default (enforce)"
        );
        assert_eq!(
            exec(&default, "cat /proc/self/attr/current"),
            "podbag-default (enforce)"
        );
        let local = run("aa-local", &looping, profile(2, "podbag-test-oci-deny-tmp")).unwrap();
        assert_eq!(
            exec(&local, "cat /proc/1/attr/current"),
            "podbag-test-oci-deny-tmp (enforce)"
        );
        let touched = exec(&local, "touch /tmp/x; echo rc=$?");
        assert!(touched.contains("Permission denied"), "{touched}");
        // runc's `kill` (labelled `runc` on Ubuntu) reaches a confined container: the stop
        // signal ends it at once.
        for ctr in [&default, &local] {
            let started = Instant::now();
            ok(&cri(&["stop", "-t", "20", ctr]));
            let took = started.elapsed();
            assert!(took < Duration::from_secs(5), "{ctr}: {took:?}");
        }
        let missing = run("aa-missing", &looping, profile(2, "podbag-test-missing")).unwrap_err();
        assert!(missing.contains("is not loaded"), "{missing}");
    } else {
        eprintln!("AppArmor is off: its checks are skipped");
    }

    // A Bidirectional mount: the container's mount below it reaches the host; a source
    // that is not shared is refused; nothing the runtime mounts on the root leaks out.
    let bidir = |name: &str, host_path: &Path, command: &[&str]| {
        run(
            name,
            command,
            serde_json::json!({
                "mounts": [{"container_path": "/data", "host_path": host_path, "propagation": 2}],
                "linux": {"security_context": {"privileged": true}}
            }),
        )
    };
    let writer = bidir(
        "writer",
        &shared,
        &[
            "sh",
            "-c",
            "mkdir -p /data/inner && mount -t tmpfs tmpfs /data/inner && echo hello >/data/inner/file && exec sleep 300",
        ],
    )
    .unwrap();
    let file = shared.join("inner/file");
    assert!(
        wait_for(&|| std::fs::read_to_string(&file).unwrap_or_default() == "hello\n"),
        "the host never saw the container's mount"
    );
    let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
    let point = |l: &str| l.split(' ').nth(4).unwrap_or("").to_string();
    let roots: Vec<String> = info
        .lines()
        .filter(|l| l.contains(" - overlay ") && l.contains(&writer))
        .map(point)
        .collect();
    assert!(!roots.is_empty(), "the root is mounted on the host: {info}");
    let leaked: Vec<&str> = info
        .lines()
        .filter(|l| {
            let p = point(l);
            roots.iter().any(|r| p.starts_with(&format!("{r}/")))
        })
        .collect();
    assert!(leaked.is_empty(), "{leaked:?}");
    let blocked = bidir("blocked", &private, &["sleep", "300"]).unwrap_err();
    assert!(blocked.contains("which is not shared"), "{blocked}");
    ok(&cri(&["stop", "-t", "1", &writer]));
    ok(&cri(&["rm", &writer]));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hello\n");

    // An image volume: podbag mounts it on the host, read-only and noexec, and the runtime
    // binds it; its mounts go with the container.
    let img = run(
        "img",
        &["sleep", "300"],
        serde_json::json!({"mounts": [
            {"container_path": "/img", "image": {"image": vol}},
            {"container_path": "/hello", "image": {"image": vol}, "image_sub_path": "data/hello.txt"}
        ]}),
    )
    .unwrap();
    assert_eq!(exec(&img, "cat /img/data/hello.txt"), "hello");
    assert_eq!(exec(&img, "cat /hello"), "hello");
    let touched = exec(&img, "touch /img/x 2>&1; echo rc=$?");
    assert!(touched.contains("Read-only file system"), "{touched}");
    let ran = exec(&img, "/img/data/run.sh; echo rc=$?");
    assert!(ran.contains("rc=126"), "{ran}");
    let line = exec(&img, "grep ' /img ' /proc/mounts");
    assert!(line.contains("ro,") && line.contains("noexec"), "{line}");
    ok(&cri(&["stop", "-t", "1", &img]));
    ok(&cri(&["rm", &img]));
    assert!(!mounted(&img));

    // Attach to a terminal: input, size changes and output; leaving keeps it running.
    let mut term_config = oci_ctr(&setup.image, "term", &["sh"], true);
    term_config["stdin"] = true.into();
    term_config["stdin_once"] = true.into();
    let term_ctr = ok(&create(&setup, &pod, &pod_json, term_config));
    ok(&cri(&["start", &term_ctr]));
    let (mut child, mut term) = on_terminal(
        crictl_command(&socket, &["attach", "-it", &term_ctr]),
        30,
        100,
    );
    term.write_all(b"\r").unwrap();
    read_until(&mut term, "# ", Duration::from_secs(10));
    term.write_all(b"echo hi-$((6*7))\r").unwrap();
    read_until(&mut term, "hi-42", Duration::from_secs(10));
    term.write_all(b"stty size\r").unwrap();
    read_until(&mut term, "30 100", Duration::from_secs(10));
    child.kill().unwrap();
    let _ = child.wait();
    drop(term);
    std::thread::sleep(Duration::from_secs(1));
    let inspect = ok(&cri(&["inspect", &term_ctr]));
    assert!(inspect.contains("CONTAINER_RUNNING"), "{inspect}");
    let (mut child, mut term) = on_terminal(
        crictl_command(&socket, &["attach", "-it", &term_ctr]),
        40,
        120,
    );
    term.write_all(b"stty size; echo back-$((6*7))\r").unwrap();
    let seen = read_until(&mut term, "back-42", Duration::from_secs(10));
    assert!(seen.contains("40 120"), "{seen:?}");
    term.write_all(b"exit\r").unwrap();
    assert_eq!(
        wait_with_timeout(&mut child, Duration::from_secs(10)),
        Some(0)
    );
    assert!(
        wait_for(&|| ok(&cri(&["inspect", &term_ctr])).contains("CONTAINER_EXITED")),
        "{}",
        ok(&cri(&["inspect", &term_ctr]))
    );

    // All of it went through runc.
    let log = std::fs::read_to_string(&calls).unwrap();
    for ctr in [&profiled, &writer, &img, &term_ctr] {
        assert!(
            log.lines()
                .any(|l| l.contains("create --bundle") && l.contains(ctr.as_str())),
            "{ctr}: {log}"
        );
    }
    drop(setup);
    drop(host);
}

/// Host ID 2_621_440 (40 × 65536, as the kubelet picks) maps container ID 0.
const HOST_ID: u32 = 2_621_440;

/// `start_with` for pods with user namespaces, with `extra` arguments for `cri serve`.
/// After joining the pod's user namespace, the starter has only the rights of the owner of
/// root's files, as on a host where podbag's folders belong to root: the sandbox's data
/// folder is given to root, and the test's folder above it is opened to others (only this
/// sandbox's; the sandbox removes it as root). A fake CNI plugin gives pods an address
/// (their network namespace is their own) and does nothing else.
fn start_userns(sb: Sandbox, extra: &[&str]) -> Setup {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(sb.tmp.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let owned = Command::new("sudo")
        .args(["-n", "chown", "-R", "0:0"])
        .arg(sb.data())
        .status()
        .unwrap();
    assert!(owned.success());
    let dir = cri_dir(&sb);
    for sub in ["net.d", "bin"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let plugin = dir.join("bin/fake");
    std::fs::write(
        &plugin,
        "#!/bin/sh\ncat >/dev/null\n[ \"$CNI_COMMAND\" = ADD ] && echo '{\"cniVersion\":\"1.0.0\",\"ips\":[{\"address\":\"10.88.7.2/24\"}]}'\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        dir.join("net.d/10-fake.conflist"),
        r#"{"cniVersion":"1.0.0","name":"fake","plugins":[{"type":"fake"}]}"#,
    )
    .unwrap();
    let bin = dir.join("bin").display().to_string();
    let mut args = vec!["--cni-bin-dir", bin.as_str()];
    args.extend(extra);
    start_with(sb, &args)
}

/// The kubelet's ID range for a pod with a user namespace.
fn userns_range() -> serde_json::Value {
    serde_json::json!([{"host_id": HOST_ID, "container_id": 0, "length": 65536}])
}

/// True when the AppArmor `label` confines a process with podbag-default.
///
/// With kernel.apparmor_restrict_unprivileged_unconfined=1 (Ubuntu's default), a process
/// under the `unconfined` label without CAP_MAC_OVERRIDE in the host's user namespace can
/// change its profile only by stacking: the kernel turns `exec podbag-default` into
/// `podbag-default//&unconfined` (audit: "change_profile unprivileged unconfined converted
/// to stacking"). A process in a pod's user namespace never has that capability at execve,
/// nor has CRIU's restorer once it gave a restored task its capabilities back. A stack
/// confines with every profile in it, and `unconfined` allows everything, so the stack
/// confines exactly as podbag-default does. A podbag that runs under a profile of its own
/// (`podbag-dev (unconfined)` in the test VM) gets plain `podbag-default`.
fn podbag_default(label: &str) -> bool {
    matches!(
        label,
        "podbag-default (enforce)" | "podbag-default//&unconfined (enforce)"
    )
}

/// `runp` of a pod (`name`, uid `<name>-1`) in a user namespace of its own (its own
/// network, IPC and PID namespaces; `pid` 0: one for the pod, held by `__pause`, 1: one
/// per container) on `handler`.
fn runp_userns(setup: &Setup, handler: &str, name: &str, pid: i32) -> (Output, PathBuf) {
    runp(setup, handler, &format!("{name}-1"), |c| {
        c["metadata"]["name"] = name.into();
        c["hostname"] = "userns-pod".into();
        c["linux"]["security_context"]["namespace_options"] = serde_json::json!({
            "network": 0, "pid": pid, "ipc": 0,
            "userns_options": {"mode": 0, "uids": userns_range(), "gids": userns_range()}
        });
    })
}

#[test]
fn crictl_runs_a_pod_in_its_own_user_namespace() {
    if !ready() {
        return;
    }
    let setup = start_userns(Sandbox::new(), &[]);
    let (socket, dir, image) = (
        setup.serve.socket.clone(),
        setup.dir.clone(),
        setup.image.clone(),
    );
    // The kubelet makes each container's log folder.
    std::fs::create_dir_all(dir.join("logs/main")).unwrap();
    let info: serde_json::Value =
        serde_json::from_str(&ok(&crictl(&socket, &["info", "-o", "json"]))).unwrap();
    assert_eq!(
        info["runtimeHandlers"][0]["features"]["user_namespaces"], true,
        "{info}"
    );
    let range = userns_range();
    let (out, pod_json) = runp_userns(&setup, "", "u", 0);
    let pod = ok(&out);
    let status: serde_json::Value =
        serde_json::from_str(&ok(&crictl(&socket, &["inspectp", "-o", "json", &pod]))).unwrap();
    let userns = &status["status"]["linux"]["namespaces"]["options"]["usernsOptions"];
    assert_eq!(userns["uids"][0]["hostId"], HOST_ID, "{status}");

    // A container with a volume and an OOM score, and a sibling that runs as user 1000.
    let vol = dir.join("vol");
    std::fs::create_dir_all(&vol).unwrap();
    // A CreateContainer whose pod config leaves the user namespace out: the container
    // still goes into the pod's, with the maps the pod was made with.
    let mut bare_pod: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&pod_json).unwrap()).unwrap();
    bare_pod["linux"]["security_context"]["namespace_options"]
        .as_object_mut()
        .unwrap()
        .remove("userns_options");
    let bare_pod_json = dir.join("bare-pod.json");
    std::fs::write(&bare_pod_json, bare_pod.to_string()).unwrap();
    let run = |config: serde_json::Value, pod_config: &Path| {
        let id = ok(&create(&setup, &pod, pod_config, config));
        ok(&crictl(&socket, &["start", &id]));
        id
    };
    let main = run(
        serde_json::json!({
            "metadata": {"name": "main"},
            "image": {"image": image},
            "command": ["sh", "-c", "echo started; exec sleep 3017"],
            "log_path": "main/0.log",
            "mounts": [{"container_path": "/data", "host_path": vol,
                        "uid_mappings": range, "gid_mappings": range}],
            "linux": {"resources": {"oom_score_adj": -500}}
        }),
        &pod_json,
    );
    let user = run(
        serde_json::json!({
            "metadata": {"name": "user"},
            "image": {"image": image},
            "command": ["sleep", "3018"],
            "linux": {"security_context": {"run_as_user": {"value": 1000}}}
        }),
        &bare_pod_json,
    );
    let sh =
        |ctr: &str, script: &str| ok(&crictl(&socket, &["exec", "-s", ctr, "sh", "-c", script]));
    let words = |s: String| s.split_whitespace().map(String::from).collect::<Vec<_>>();
    assert_eq!(sh(&main, "id -u"), "0");
    assert_eq!(
        words(sh(&main, "cat /proc/self/uid_map")),
        ["0", "2621440", "65536"]
    );
    assert_eq!(sh(&main, "stat -c %u:%g /etc/passwd"), "0:0");
    assert_eq!(sh(&main, "hostname"), "userns-pod");
    assert_eq!(
        words(sh(&main, "cat /proc/sys/net/ipv4/ping_group_range")),
        ["0", "65535"]
    );
    assert!(sh(&main, "tr '\\0' ' ' </proc/1/cmdline").contains("__pause"));
    use std::os::unix::fs::MetadataExt;
    assert_eq!(
        sh(&main, "stat -c %u /data"),
        std::fs::metadata(&vol).unwrap().uid().to_string()
    );
    sh(&main, "touch /data/made-inside");
    assert_eq!(std::fs::metadata(vol.join("made-inside")).unwrap().uid(), 0);
    // Streamed exec (SPDY) and logs.
    assert_eq!(stdout(&crictl(&socket, &["exec", &main, "id", "-u"])), "0");
    let mut logs = String::new();
    for _ in 0..50 {
        logs = stdout(&crictl(&socket, &["logs", &main]));
        if logs.contains("started") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(logs, "started");
    // On the host: the processes run as the pod's IDs, in one user namespace.
    let pid_of = |command: &str| {
        let out = Command::new("pgrep")
            .args(["-xf", command])
            .output()
            .unwrap();
        stdout(&out).parse::<u32>().unwrap()
    };
    let (main_pid, user_pid) = (pid_of("sleep 3017"), pid_of("sleep 3018"));
    assert_eq!(host_uid(main_pid), HOST_ID);
    assert_eq!(
        std::fs::read_to_string(format!("/proc/{main_pid}/oom_score_adj"))
            .unwrap()
            .trim(),
        "-500"
    );
    assert_eq!(host_uid(user_pid), HOST_ID + 1000);
    let user_ns = |pid: u32| {
        let out = Command::new("sudo")
            .args(["-n", "readlink"])
            .arg(format!("/proc/{pid}/ns/user"))
            .output()
            .unwrap();
        ok(&out)
    };
    assert_eq!(user_ns(main_pid), user_ns(user_pid));

    for ctr in [&main, &user] {
        ok(&crictl(&socket, &["stop", "-t", "1", ctr]));
        ok(&crictl(&socket, &["rm", ctr]));
    }
    ok(&crictl(&socket, &["stopp", &pod]));
    ok(&crictl(&socket, &["rmp", &pod]));
    assert_eq!(ok(&crictl(&socket, &["pods", "-q"])), "");
    // The user namespace was released with the others.
    let held = Command::new("sudo")
        .args(["-n", "ls", "-A"])
        .arg(setup.sb.runtime().join("cri/ns"))
        .output()
        .unwrap();
    assert_eq!(stdout(&held), "");
    drop(setup);
}

/// The first `Uid:` value of process `pid`: its real user on the host.
fn host_uid(pid: u32) -> u32 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let line = status.lines().find(|l| l.starts_with("Uid:")).unwrap();
    line.split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u32>()
        .unwrap()
}

/// A pod with `hostUsers: false` and the other features: image volumes (composefs and
/// hard-link trees) with the image's owners, read-only and noexec; seccomp and AppArmor
/// profiles in its containers and execs; attach to a terminal; a Bidirectional mount and
/// an OCI handler refused with a clear error.
#[test]
fn crictl_user_namespace_pods_meet_the_other_features() {
    if !ready() {
        return;
    }
    for sb in [
        Sandbox::new(),
        Sandbox::with_env("PODBAG_IMAGE_MOUNT", "hardlink"),
    ] {
        let method = sb
            .env
            .iter()
            .find(|(k, _)| k == "PODBAG_IMAGE_MOUNT")
            .map_or("default", |(_, v)| v.as_str())
            .to_string();
        let first = method == "default";
        let handlers = handlers_file(
            &sb,
            serde_json::json!({"handlers": [{"name": "runc", "kind": "oci", "path": "/bin/false"}]}),
        );
        let setup = start_userns(sb, &["--runtime-handlers", &handlers]);
        let (socket, dir) = (setup.serve.socket.clone(), setup.dir.clone());
        let cri = |args: &[&str]| crictl(&socket, args);
        let vol = volume_image(&setup);
        let (out, pod_json) = runp_userns(&setup, "", "mix", 1);
        let pod = ok(&out);
        // A container with `extra` settings: its ID, or crictl's error output.
        let run = |name: &str, command: &[&str], extra: serde_json::Value| {
            let mut config = serde_json::json!({
                "metadata": {"name": name},
                "image": {"image": setup.image},
                "command": command,
                "log_path": format!("{name}.log")
            });
            for (key, value) in extra.as_object().unwrap() {
                config[key] = value.clone();
            }
            let out = create(&setup, &pod, &pod_json, config);
            if !out.status.success() {
                return Err(stderr(&out));
            }
            let id = stdout(&out);
            let out = cri(&["start", &id]);
            if !out.status.success() {
                return Err(stderr(&out));
            }
            Ok(id)
        };
        let sh = |ctr: &str, script: &str| {
            let out = cri(&["exec", "-s", ctr, "sh", "-c", script]);
            format!("{}{}", stdout(&out), stderr(&out))
        };

        // Image volumes: the image's files with their owners in the pod (root's are the
        // pod root's), read-only and noexec; whole, and a file as the sub path.
        let img = run(
            "img",
            &["sleep", "300"],
            serde_json::json!({"mounts": [
                {"container_path": "/img", "image": {"image": vol}},
                {"container_path": "/hello", "image": {"image": vol},
                 "image_sub_path": "data/hello.txt"}
            ]}),
        )
        .unwrap();
        assert_eq!(sh(&img, "cat /img/data/hello.txt"), "hello", "{method}");
        assert_eq!(sh(&img, "cat /hello"), "hello", "{method}");
        assert_eq!(
            sh(&img, "stat -c %u:%g /img/data/hello.txt /hello"),
            "0:0\n0:0",
            "{method}"
        );
        let touched = sh(&img, "touch /img/x 2>&1; echo rc=$?");
        assert!(
            touched.contains("Read-only file system"),
            "{method}: {touched}"
        );
        let ran = sh(&img, "/img/data/run.sh; echo rc=$?");
        assert!(ran.contains("rc=126"), "{method}: {ran}");
        let line = sh(&img, "grep ' /img ' /proc/mounts");
        assert!(
            line.contains("ro,") && line.contains("noexec"),
            "{method}: {line}"
        );
        ok(&cri(&["stop", "-t", "1", &img]));
        ok(&cri(&["rm", &img]));
        let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        assert!(!mountinfo.contains("image-stage"), "{method}: {mountinfo}");
        if !first {
            drop(setup);
            continue;
        }

        // The runtime handler `runc` reports no user namespaces, and a pod with one is
        // refused on it at once.
        let info: serde_json::Value =
            serde_json::from_str(&ok(&cri(&["info", "-o", "json"]))).unwrap();
        let features = |name: &str| {
            info["runtimeHandlers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|h| h["name"].as_str().unwrap_or("") == name)
                .map(|h| h["features"]["user_namespaces"].clone())
        };
        assert_eq!(features(""), Some(serde_json::json!(true)), "{info}");
        assert_ne!(features("runc"), Some(serde_json::json!(true)), "{info}");
        let (refused, _) = runp_userns(&setup, "runc", "oci", 1);
        assert!(!refused.status.success());
        let why = stderr(&refused);
        assert!(
            why.contains("InvalidArgument") && why.contains("does not support user namespaces"),
            "{why}"
        );

        // A Bidirectional mount: refused with a clear error, as Kubernetes forbids it too.
        let shared = dir.join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        let bidir = run(
            "bidir",
            &["sleep", "300"],
            serde_json::json!({"mounts": [{"container_path": "/data", "host_path": shared,
                "propagation": 2, "uid_mappings": userns_range(), "gid_mappings": userns_range()}]}),
        )
        .unwrap_err();
        assert!(
            bidir.contains("Unimplemented")
                && bidir.contains("propagation")
                && bidir.contains("hostUsers"),
            "{bidir}"
        );

        // seccomp: a Localhost profile in the container and its execs.
        let deny_mkdir = dir.join("deny-mkdir.json");
        std::fs::write(
            &deny_mkdir,
            r#"{"defaultAction":"SCMP_ACT_ALLOW","syscalls":[{"names":["mkdir","mkdirat"],"action":"SCMP_ACT_ERRNO","errnoRet":1}]}"#,
        )
        .unwrap();
        let profiled = run(
            "seccomp",
            &["sleep", "300"],
            serde_json::json!({"linux": {"security_context": {"seccomp":
                {"profile_type": 2, "localhost_ref": deny_mkdir.display().to_string()}}}}),
        )
        .unwrap();
        let denied = sh(&profiled, "mkdir /tmp/b; echo rc=$?");
        assert!(
            denied.contains("Operation not permitted") && denied.contains("rc=1"),
            "{denied}"
        );
        assert!(sh(&profiled, "cat /proc/1/status").contains("Seccomp:\t2\n"));

        // AppArmor (where it is on): the container's first process and its execs, direct
        // and on a terminal, run under podbag-default; the stop signal reaches it.
        let apparmor = std::fs::read_to_string("/sys/module/apparmor/parameters/enabled")
            .is_ok_and(|v| v.starts_with('Y'));
        if apparmor {
            let looping = [
                "sh",
                "-c",
                "trap \"exit 0\" TERM; while :; do sleep 1; done",
            ];
            let confined = run("aa", &looping, serde_json::json!({})).unwrap();
            for file in ["/proc/1/attr/current", "/proc/self/attr/current"] {
                let label = sh(&confined, &format!("cat {file}"));
                assert!(podbag_default(&label), "{file}: {label}");
            }
            let (mut exec, mut term) = on_terminal(
                crictl_command(&socket, &["exec", "-it", &confined, "sh"]),
                30,
                100,
            );
            term.write_all(b"echo label-$(cat /proc/self/attr/current)-end\r")
                .unwrap();
            let seen = read_until(&mut term, "(enforce)-end", Duration::from_secs(10));
            // The terminal echoes the command first: the label is after the last `label-`.
            let label = seen
                .rsplit("label-")
                .next()
                .and_then(|rest| rest.split("-end").next())
                .unwrap_or_default();
            assert!(podbag_default(label), "{seen:?}");
            term.write_all(b"exit\r").unwrap();
            assert_eq!(
                wait_with_timeout(&mut exec, Duration::from_secs(10)),
                Some(0)
            );
            let started = Instant::now();
            ok(&cri(&["stop", "-t", "20", &confined]));
            assert!(started.elapsed() < Duration::from_secs(5));
        } else {
            eprintln!("AppArmor is off: its checks are skipped");
        }

        // Attach to a terminal: input, size changes, output; leaving keeps it running.
        let term_ctr = run(
            "term",
            &["sh"],
            serde_json::json!({"stdin": true, "stdin_once": true, "tty": true}),
        )
        .unwrap();
        let (mut child, mut term) = on_terminal(
            crictl_command(&socket, &["attach", "-it", &term_ctr]),
            30,
            100,
        );
        term.write_all(b"\r").unwrap();
        read_until(&mut term, "# ", Duration::from_secs(10));
        term.write_all(b"echo hi-$((6*7)) $(id -u)\r").unwrap();
        read_until(&mut term, "hi-42 0", Duration::from_secs(10));
        term.write_all(b"stty size\r").unwrap();
        read_until(&mut term, "30 100", Duration::from_secs(10));
        child.kill().unwrap();
        let _ = child.wait();
        drop(term);
        std::thread::sleep(Duration::from_secs(1));
        assert!(ok(&cri(&["inspect", &term_ctr])).contains("CONTAINER_RUNNING"));
        let (mut child, mut term) = on_terminal(
            crictl_command(&socket, &["attach", "-it", &term_ctr]),
            40,
            120,
        );
        term.write_all(b"stty size; echo back-$((6*7))\r").unwrap();
        let seen = read_until(&mut term, "back-42", Duration::from_secs(10));
        assert!(seen.contains("40 120"), "{seen:?}");
        term.write_all(b"exit\r").unwrap();
        assert_eq!(
            wait_with_timeout(&mut child, Duration::from_secs(10)),
            Some(0)
        );
        assert!(wait_for(
            &|| ok(&cri(&["inspect", &term_ctr])).contains("CONTAINER_EXITED")
        ));
        drop(setup);
    }
}

/// A pod `name` (uid `<name>-1`) from the setup's configuration, with its logs in
/// `logs/<name>`: its ID and its configuration file.
fn run_pod(setup: &Setup, name: &str) -> (String, PathBuf) {
    let logs = setup.dir.join("logs").join(name);
    pod_with(setup, &format!("{name}-1"), |c| {
        c["metadata"]["name"] = name.into();
        c["log_directory"] = logs.display().to_string().into();
    })
}

/// A file only root can read (the archive is mode 0600).
fn read_as_root(path: &std::path::Path) -> Vec<u8> {
    let out = Command::new("sudo")
        .args(["-n", "cat"])
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    out.stdout
}

/// The entry names of a tar, and the contents of one entry.
fn tar_names(tar: &[u8]) -> Vec<String> {
    tar::Archive::new(tar)
        .entries()
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let name = e.path().unwrap().display().to_string();
            name.trim_end_matches('/').to_string()
        })
        .collect()
}

fn tar_file(tar: &[u8], name: &str) -> Vec<u8> {
    use std::io::Read;
    let mut a = tar::Archive::new(tar);
    for e in a.entries().unwrap() {
        let mut e = e.unwrap();
        if e.path().unwrap().to_str() == Some(name) {
            let mut out = Vec::new();
            e.read_to_end(&mut out).unwrap();
            return out;
        }
    }
    panic!("{name} is not in the archive: {:?}", tar_names(tar));
}

/// The CRIU dump log of a checkpoint archive (the `dump.log` tar entry).
fn dump_log_of(tar: &[u8]) -> Vec<u8> {
    tar_file(tar, "dump.log")
}

/// The dump log a failed checkpoint left staged (`<data>/containers/<ctr>/checkpoint.work/dump.log`),
/// read as root and bounded to its last 20 lines. Best-effort: the server captures the
/// log into its error before cleanup removes the staging directory, so by the time the
/// test sees the failure the file is usually already gone and its excerpt in `stderr`
/// (below) is the preserved copy.
fn staged_dump_log(setup: &Setup, ctr: &str) -> String {
    let path = setup
        .sb
        .data()
        .join("containers")
        .join(ctr)
        .join("checkpoint.work")
        .join("dump.log");
    // Bound the bytes read from disk before collecting stdout in memory.
    let out = Command::new("sudo")
        .args(["-n", "tail", "-c", "65536"])
        .arg(&path)
        .output();
    format_staged_dump_log(out)
}

fn format_staged_dump_log(out: std::io::Result<std::process::Output>) -> String {
    match out {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let excerpt = podbag::checkpoint::criu::log_excerpt(&text);
            if excerpt.is_empty() {
                "(staged dump.log is empty)".to_string()
            } else {
                excerpt
            }
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            let err = err.trim();
            if err.contains("No such file or directory") {
                "(staged dump.log unavailable: removed with the staging directory; \
                 see the dump log excerpt in the RPC error above)"
                    .to_string()
            } else if err.is_empty() {
                format!("(could not read staged dump.log: exit {})", out.status)
            } else {
                format!(
                    "(could not read staged dump.log: exit {}; stderr: {err})",
                    out.status
                )
            }
        }
        Err(err) => format!("(could not read staged dump.log: failed to run sudo tail: {err})"),
    }
}

/// Phase durations captured around a checkpoint test so timeouts can be
/// attributed to container start, readiness wait, or the checkpoint command itself.
#[derive(Clone, Copy, Debug)]
struct PhaseTimings {
    start_elapsed: Option<Duration>,
    ready_elapsed: Option<Duration>,
    checkpoint_elapsed: Duration,
}

/// Report a failed checkpoint command with attempt number (when repeated),
/// separate phase durations, exit status, stdout/stderr, and any staged CRIU dump log.
fn checkpoint_failure(
    setup: &Setup,
    ctr: &str,
    attempt: Option<(usize, usize)>,
    timings: PhaseTimings,
    rpc_error: &str,
) -> ! {
    let attempt_label = match attempt {
        Some((n, total)) => format!(" on attempt {n}/{total}"),
        None => String::new(),
    };
    panic!(
        "checkpoint failed{attempt_label} \
         (start={:?}, ready={:?}, checkpoint={:?}):\n\
         error: {rpc_error}\ndump log:\n{}",
        timings.start_elapsed,
        timings.ready_elapsed,
        timings.checkpoint_elapsed,
        staged_dump_log(setup, ctr)
    )
}

/// The lines of a container's log (crictl logs).
fn log_lines(socket: &str, ctr: &str) -> Vec<String> {
    stdout(&crictl(socket, &["logs", ctr]))
        .lines()
        .map(str::to_string)
        .collect()
}

/// Wait until the log has more than `n` lines; its length.
fn log_grows_past(socket: &str, ctr: &str, n: usize) -> usize {
    for _ in 0..100 {
        let now = log_lines(socket, ctr).len();
        if now > n {
            return now;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the log of {ctr} stays at {n} lines");
}

fn criu_found() -> bool {
    let found = Command::new("sudo")
        .args(["-n", "criu", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !found {
        eprintln!("skipped: criu is not installed");
    }
    found
}

/// A counter in a pod on the host's network, checkpointed to `<dir>/checkpoints/<pod>.tar`.
struct Counter {
    pod: String,
    pod_json: PathBuf,
    ctr: String,
    archive: PathBuf,
    timings: PhaseTimings,
}

// A checkpoint can freeze the shell at any instruction. Publish each whole count
// before logging it so the archive and a live reader always see a number.
// The counter's children are short-lived (sleep 0.1), so the checkpoint tests
// of it also cover short-lived children.
const COUNTER: &str = "rm /etc/motd; echo kept > /root/note; i=0; while :; do \
    echo $i > /tmp/count.next && mv /tmp/count.next /tmp/count || exit 1; \
    echo $i; i=$((i+1)); sleep 0.1; done";

fn counter_config(
    image: &str,
    dir: &std::path::Path,
    extra: serde_json::Value,
) -> serde_json::Value {
    let mut config = serde_json::json!({
        "metadata": {"name": "counter"},
        "image": {"image": image},
        "command": ["sh", "-c", COUNTER],
        "log_path": "counter/0.log",
        "mounts": [{"container_path": "/data", "host_path": dir.join("data")}]
    });
    for (k, v) in extra.as_object().unwrap() {
        config[k] = v.clone();
    }
    config
}

/// Checkpoint `ctr` to `<dir>/checkpoints/<name>.tar`, returning the archive path
/// and the duration of the `CheckpointContainer` RPC alone (excluding directory setup).
fn checkpoint(
    setup: &Setup,
    ctr: &str,
    name: &str,
) -> Result<(PathBuf, Duration), (String, Duration)> {
    let folder = setup.dir.join("checkpoints");
    let made = Command::new("sudo")
        .args(["-n", "install", "-d", "-m", "0755"])
        .arg(&folder)
        .status()
        .unwrap();
    assert!(made.success());
    let archive = folder.join(format!("{name}.tar"));
    let started = Instant::now();
    let res = cri_checkpoint(
        &setup.serve.socket,
        ctr,
        &archive.display().to_string(),
        CHECKPOINT_SERVER_TIMEOUT_SECS,
        CHECKPOINT_CLIENT_TIMEOUT,
    );
    let elapsed = started.elapsed();
    match res {
        Ok(()) => Ok((archive, elapsed)),
        Err(err) => Err((err, elapsed)),
    }
}

/// Number of consecutive runs for checkpoint stability checks.
const CHECKPOINT_REPEATS: usize = 2;

/// A counter (with `extra` settings) in a new pod `pod`, checkpointed while it counts.
fn checkpointed_counter(
    setup: &Setup,
    pod: &str,
    extra: serde_json::Value,
    attempt: Option<(usize, usize)>,
) -> Counter {
    let socket = &setup.serve.socket;
    std::fs::create_dir_all(setup.dir.join("data")).unwrap();
    let (pod_id, pod_json) = run_pod(setup, pod);
    let config = counter_config(&setup.image, &setup.dir, extra);
    let ctr = ok(&create(setup, &pod_id, &pod_json, config));

    let start_started = Instant::now();
    let start_out = crictl(socket, &["start", &ctr]);
    let start_elapsed = start_started.elapsed();
    if !start_out.status.success() {
        panic!(
            "container start failed after {start_elapsed:?} (attempt={attempt:?}, exit={}):\n\
             stdout: {}\nstderr: {}\n",
            start_out.status,
            stdout(&start_out),
            stderr(&start_out),
        );
    }

    let ready_started = Instant::now();
    log_grows_past(socket, &ctr, 10);
    let ready_elapsed = ready_started.elapsed();

    let (archive, checkpoint_elapsed) = match checkpoint(setup, &ctr, pod) {
        Ok(res) => res,
        Err((out, checkpoint_elapsed)) => checkpoint_failure(
            setup,
            &ctr,
            attempt,
            PhaseTimings {
                start_elapsed: Some(start_elapsed),
                ready_elapsed: Some(ready_elapsed),
                checkpoint_elapsed,
            },
            &out,
        ),
    };
    let timings = PhaseTimings {
        start_elapsed: Some(start_elapsed),
        ready_elapsed: Some(ready_elapsed),
        checkpoint_elapsed,
    };
    eprintln!(
        "checkpointed_counter[{pod}] attempt={attempt:?}: start={start_elapsed:?} ready={ready_elapsed:?} checkpoint={checkpoint_elapsed:?}"
    );
    Counter {
        pod: pod_id,
        pod_json,
        ctr,
        archive,
        timings,
    }
}

/// The refusal tests only need a valid archive. A single sleeping process has no
/// short-lived children for CRIU to catch while it freezes the container.
fn checkpointed_sleeper(setup: &Setup) -> PathBuf {
    let (pod, pod_json) = run_pod(setup, "source");
    let data = setup.dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let config = serde_json::json!({
        "metadata": {"name": "source"},
        "image": {"image": setup.image},
        "command": ["sleep", "300"],
        "log_path": "source/0.log",
        "mounts": [{"container_path": "/data", "host_path": data}]
    });
    let ctr = ok(&create(setup, &pod, &pod_json, config));

    let start_started = Instant::now();
    let start_out = crictl(&setup.serve.socket, &["start", &ctr]);
    let start_elapsed = start_started.elapsed();
    if !start_out.status.success() {
        panic!(
            "container start failed after {start_elapsed:?} (exit={}):\n\
             stdout: {}\nstderr: {}\n",
            start_out.status,
            stdout(&start_out),
            stderr(&start_out),
        );
    }

    let (archive, checkpoint_elapsed) = match checkpoint(setup, &ctr, "source") {
        Ok(res) => res,
        Err((out, checkpoint_elapsed)) => checkpoint_failure(
            setup,
            &ctr,
            None,
            PhaseTimings {
                start_elapsed: Some(start_elapsed),
                ready_elapsed: None,
                checkpoint_elapsed,
            },
            &out,
        ),
    };
    eprintln!(
        "checkpointed_sleeper[source]: start={start_elapsed:?} checkpoint={checkpoint_elapsed:?}"
    );
    archive
}

/// The configuration of a counter restored from `archive`, with these mounts.
fn restored_counter(archive: &Path, mounts: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "metadata": {"name": "counter"},
        "image": {"image": archive},
        "log_path": "counter/0.log",
        "mounts": mounts,
    })
}

#[test]
fn crictl_checkpoints_a_running_container() {
    if !ready() || !criu_found() {
        return;
    }
    for attempt in 1..=CHECKPOINT_REPEATS {
        crictl_checkpoints_a_running_container_run(attempt, CHECKPOINT_REPEATS);
    }
}

/// The body of [`crictl_checkpoints_a_running_container`], for each repeat: a
/// running counter checkpointed to an archive, with its live state and
/// security assertions.
fn crictl_checkpoints_a_running_container_run(attempt: usize, total: usize) {
    let setup = start();
    let c = checkpointed_counter(&setup, "t", serde_json::json!({}), Some((attempt, total)));
    let _ = c.timings;
    let socket = setup.serve.socket.clone();
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&c.archive).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let tar = read_as_root(&c.archive);
    let names = tar_names(&tar);
    for name in [
        "checkpoint/inventory.img",
        "config.dump",
        "spec.dump",
        "dump.log",
        "podbag.json",
        "rootfs-diff.tar",
        "deleted.files",
        "io.kubernetes.cri-o.LogPath",
    ] {
        assert!(names.iter().any(|n| n == name), "{name} missing: {names:?}");
    }
    // The CRIU dump log of a successful checkpoint. (On failure the log is
    // captured into the error report instead: see `checkpoint_failure`.)
    let dump_log = dump_log_of(&tar);
    assert!(!dump_log.is_empty(), "the CRIU dump log is empty");
    let config: serde_json::Value = serde_json::from_slice(&tar_file(&tar, "config.dump")).unwrap();
    assert_eq!(config["id"], c.ctr.as_str());
    assert_eq!(config["runtime"], "podbag");
    let deleted: Vec<String> = serde_json::from_slice(&tar_file(&tar, "deleted.files")).unwrap();
    assert!(deleted.contains(&"/etc/motd".to_string()), "{deleted:?}");
    let diff = tar_file(&tar, "rootfs-diff.tar");
    let changed = tar_names(&diff);
    for name in ["root/note", "tmp/count"] {
        assert!(changed.iter().any(|n| n == name), "{name}: {changed:?}");
    }
    let podbag: serde_json::Value = serde_json::from_slice(&tar_file(&tar, "podbag.json")).unwrap();
    assert!(
        podbag["mounts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["key"] == "/data" && m["from_spec"] == true),
        "{podbag}"
    );

    // It still runs.
    let inspect = ok(&crictl(&socket, &["inspect", &c.ctr]));
    assert!(inspect.contains("CONTAINER_RUNNING"), "{inspect}");
    let lines = log_lines(&socket, &c.ctr).len();
    log_grows_past(&socket, &c.ctr, lines);

    // A location that cannot be written: it fails, and the container runs on, thawed.
    let failed = crictl(
        &socket,
        &["checkpoint", "--export=/proc/podbag-none/ck.tar", &c.ctr],
    );
    assert!(!failed.status.success(), "{}", stdout(&failed));
    let lines = log_lines(&socket, &c.ctr).len();
    log_grows_past(&socket, &c.ctr, lines);
    let info: serde_json::Value =
        serde_json::from_str(&ok(&crictl(&socket, &["inspect", &c.ctr]))).unwrap();
    let cgroup = std::path::Path::new(info["info"]["cgroup"].as_str().unwrap());
    let freeze = std::fs::read_to_string(cgroup.join("cgroup.freeze")).unwrap();
    assert_eq!(freeze.trim(), "0");

    // A container that reads input cannot be checkpointed.
    let reader = ok(&create(
        &setup,
        &c.pod,
        &c.pod_json,
        serde_json::json!({
            "metadata": {"name": "reader"},
            "image": {"image": setup.image},
            "command": ["sh", "-c", "cat"],
            "stdin": true,
            "log_path": "reader/0.log"
        }),
    ));
    ok(&crictl(&socket, &["start", &reader]));
    let refused = crictl(
        &socket,
        &[
            "checkpoint",
            &format!("--export={}", setup.dir.join("reader.tar").display()),
            &reader,
        ],
    );
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("Unimplemented"),
        "{}",
        stderr(&refused)
    );
    drop(setup);
}

fn sha256_as_root(path: &std::path::Path) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(read_as_root(path));
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn crictl_restores_a_checkpoint_into_a_new_pod() {
    if !ready() || !criu_found() {
        return;
    }
    let setup = start();
    let c = checkpointed_counter(&setup, "t", serde_json::json!({}), None);
    let socket = setup.serve.socket.clone();
    let sum = sha256_as_root(&c.archive);
    let tar = read_as_root(&c.archive);
    let at: i64 = String::from_utf8(tar_file(&tar_file(&tar, "rootfs-diff.tar"), "tmp/count"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let (pod2, pod2_json) = run_pod(&setup, "t2");
    std::fs::create_dir_all(setup.dir.join("data2")).unwrap();
    let restored_config = |mounts: bool| {
        let mut config = serde_json::json!({
            "metadata": {"name": "counter"},
            "image": {"image": c.archive},
            "log_path": "counter/0.log",
        });
        if mounts {
            config["mounts"] = serde_json::json!([{"container_path": "/data", "host_path": setup.dir.join("data2")}]);
        }
        config
    };
    // A link to it in a folder the test user owns is not trusted: the link could be
    // turned to another file between the check and the read. The archive itself is.
    let link = setup.dir.join("link.tar");
    std::os::unix::fs::symlink(&c.archive, &link).unwrap();
    let mut untrusted = restored_config(true);
    untrusted["image"]["image"] = link.display().to_string().into();
    let refused = create(&setup, &pod2, &pod2_json, untrusted);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("symbolic link"),
        "{}",
        stderr(&refused)
    );
    let refused = create(&setup, &pod2, &pod2_json, restored_config(false));
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("needs mounts at: /data"),
        "{}",
        stderr(&refused)
    );
    let restored = ok(&create(&setup, &pod2, &pod2_json, restored_config(true)));
    let inspect = ok(&crictl(&socket, &["inspect", &restored]));
    assert!(inspect.contains("CONTAINER_CREATED"), "{inspect}");

    ok(&crictl(&socket, &["start", &restored]));
    wait_running(&socket, &restored);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let counts: Vec<i64> = log_lines(&socket, &restored)
        .iter()
        .map(|l| {
            l.trim()
                .parse()
                .unwrap_or_else(|_| panic!("not a count: {l:?}"))
        })
        .collect();
    assert_eq!(counts.first(), Some(&0), "the old log comes first");
    assert!(counts.windows(2).all(|w| w[0] <= w[1]), "{counts:?}");
    assert!(*counts.last().unwrap() > at, "{counts:?} stays at {at}");
    let exec = |args: &[&str]| {
        let mut all = vec!["exec", "-s", restored.as_str()];
        all.extend_from_slice(args);
        crictl(&socket, &all)
    };
    assert_eq!(ok(&exec(&["cat", "/root/note"])), "kept");
    assert!(!exec(&["test", "-e", "/etc/motd"]).status.success());
    let now: i64 = ok(&exec(&["cat", "/tmp/count"])).parse().unwrap();
    assert!(now > at, "{now} <= {at}");

    // The archive is only read: the same again works.
    assert_eq!(sha256_as_root(&c.archive), sum);
    let mut again = restored_config(true);
    again["metadata"]["name"] = "again".into();
    again["log_path"] = "again/0.log".into();
    let second = ok(&create(&setup, &pod2, &pod2_json, again));
    ok(&crictl(&socket, &["rm", &second]));

    ok(&crictl(&socket, &["stop", "-t", "1", &restored]));
    let inspect = ok(&crictl(&socket, &["inspect", &restored]));
    assert!(inspect.contains("CONTAINER_EXITED"), "{inspect}");
    ok(&crictl(&socket, &["rm", &restored]));
    for pod in [&c.pod, &pod2] {
        ok(&crictl(&socket, &["stopp", pod]));
        ok(&crictl(&socket, &["rmp", pod]));
    }
    assert_eq!(ok(&crictl(&socket, &["pods", "-q"])), "");
    drop(setup);
}

fn wait_running(socket: &str, ctr: &str) {
    for _ in 0..100 {
        if ok(&crictl(socket, &["inspect", ctr])).contains("CONTAINER_RUNNING") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!(
        "{ctr} does not run: {}",
        ok(&crictl(socket, &["inspect", ctr]))
    );
}

#[test]
fn crictl_restores_a_container_with_a_terminal() {
    if !ready() || !criu_found() {
        return;
    }
    let setup = start();
    let c = checkpointed_counter(&setup, "t", serde_json::json!({"tty": true}), None);
    let socket = setup.serve.socket.clone();
    let tar = read_as_root(&c.archive);
    let at: i64 = String::from_utf8(tar_file(&tar_file(&tar, "rootfs-diff.tar"), "tmp/count"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let (pod2, pod2_json) = run_pod(&setup, "t2");
    std::fs::create_dir_all(setup.dir.join("data2")).unwrap();
    let restored = ok(&create(
        &setup,
        &pod2,
        &pod2_json,
        serde_json::json!({
            "metadata": {"name": "counter"},
            "image": {"image": c.archive},
            "log_path": "counter/0.log",
            "mounts": [{"container_path": "/data", "host_path": setup.dir.join("data2")}]
        }),
    ));
    ok(&crictl(&socket, &["start", &restored]));
    wait_running(&socket, &restored);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let last: i64 = log_lines(&socket, &restored)
        .last()
        .map(|l| l.trim().parse().unwrap())
        .unwrap();
    assert!(last > at, "the log stays at {last}, the archive had {at}");
    ok(&crictl(&socket, &["stop", "-t", "1", &restored]));
    let inspect = ok(&crictl(&socket, &["inspect", &restored]));
    assert!(inspect.contains("CONTAINER_EXITED"), "{inspect}");
    drop(setup);
}

/// A shell on a terminal, checkpointed while it waits for input and restored into a new
/// pod: `crictl attach -it` reaches the restored terminal, which the keeper holds.
#[test]
fn crictl_attaches_to_a_restored_terminal() {
    if !ready() || !criu_found() {
        return;
    }
    let setup = start();
    let socket = setup.serve.socket.clone();
    let shell = |image: &str| {
        serde_json::json!({
            "metadata": {"name": "term"},
            "image": {"image": image},
            "command": ["sh"],
            "stdin": true,
            "tty": true,
            "log_path": "term/0.log"
        })
    };
    let (pod, pod_json) = run_pod(&setup, "t");
    let ctr = ok(&create(&setup, &pod, &pod_json, shell(&setup.image)));
    ok(&crictl(&socket, &["start", &ctr]));
    let (mut child, mut term) =
        on_terminal(crictl_command(&socket, &["attach", "-it", &ctr]), 30, 100);
    term.write_all(b"cd /tmp; echo before-$((6*7))\r").unwrap();
    read_until(&mut term, "before-42", Duration::from_secs(10));
    child.kill().unwrap();
    let _ = child.wait();
    drop(term);
    let (archive, checkpoint_elapsed) = match checkpoint(&setup, &ctr, "term") {
        Ok(res) => res,
        Err((out, checkpoint_elapsed)) => checkpoint_failure(
            &setup,
            &ctr,
            None,
            PhaseTimings {
                start_elapsed: None,
                ready_elapsed: None,
                checkpoint_elapsed,
            },
            &out,
        ),
    };
    eprintln!("checkpointed_terminal[term]: checkpoint={checkpoint_elapsed:?}");

    let (pod2, pod2_json) = run_pod(&setup, "t2");
    let restored = ok(&create(
        &setup,
        &pod2,
        &pod2_json,
        shell(&archive.display().to_string()),
    ));
    ok(&crictl(&socket, &["start", &restored]));
    wait_running(&socket, &restored);
    // The same shell: its working folder, input, output and the terminal's size.
    let (mut child, mut term) = on_terminal(
        crictl_command(&socket, &["attach", "-it", &restored]),
        30,
        100,
    );
    term.write_all(b"\r").unwrap();
    read_until(&mut term, "# ", Duration::from_secs(10));
    term.write_all(b"echo hi-$((6*7)) $(pwd)\r").unwrap();
    read_until(&mut term, "hi-42 /tmp", Duration::from_secs(10));
    term.write_all(b"stty size\r").unwrap();
    read_until(&mut term, "30 100", Duration::from_secs(10));
    // Leaving keeps it running; a new attach reaches the same terminal.
    child.kill().unwrap();
    let _ = child.wait();
    drop(term);
    std::thread::sleep(Duration::from_secs(1));
    let inspect = ok(&crictl(&socket, &["inspect", &restored]));
    assert!(inspect.contains("CONTAINER_RUNNING"), "{inspect}");
    let (mut child, mut term) = on_terminal(
        crictl_command(&socket, &["attach", "-it", &restored]),
        40,
        120,
    );
    term.write_all(b"stty size\r").unwrap();
    read_until(&mut term, "40 120", Duration::from_secs(10));
    term.write_all(b"exit\r").unwrap();
    assert_eq!(
        wait_with_timeout(&mut child, Duration::from_secs(20)),
        Some(0)
    );
    assert!(wait_for(
        &|| ok(&crictl(&socket, &["inspect", &restored])).contains("CONTAINER_EXITED")
    ));
    drop(setup);
}

/// The host PID of a container's first process.
fn host_pid(socket: &str, ctr: &str) -> u64 {
    let info: serde_json::Value =
        serde_json::from_str(&ok(&crictl(socket, &["inspect", "-o", "json", ctr]))).unwrap();
    info["info"]["pid"].as_u64().unwrap()
}

/// Checkpoints of containers under podbag's default seccomp filter and AppArmor profile
/// (what every pod gets on an AppArmor host with the kubelet's seccompDefault), and under
/// a `Localhost` seccomp profile: the restored processes keep their profiles, whatever the
/// new container asks for.
#[test]
fn crictl_restores_the_security_profiles_of_a_checkpoint() {
    if !ready() || !criu_found() {
        return;
    }
    for attempt in 1..=CHECKPOINT_REPEATS {
        crictl_restores_the_security_profiles_of_a_checkpoint_run(attempt, CHECKPOINT_REPEATS);
    }
}

/// The body of [`crictl_restores_the_security_profiles_of_a_checkpoint`], for
/// each repeat: checkpoints of containers under the default security profiles
/// and under a Localhost profile, with the restored processes' security
/// assertions.
fn crictl_restores_the_security_profiles_of_a_checkpoint_run(attempt: usize, total: usize) {
    let apparmor = std::fs::read_to_string("/sys/module/apparmor/parameters/enabled")
        .is_ok_and(|v| v.starts_with('Y'));
    if !apparmor {
        eprintln!("AppArmor is off: only the seccomp checks run");
    }
    let setup = start();
    let socket = setup.serve.socket.clone();
    let deny_mkdir = setup.dir.join("deny-mkdir.json");
    std::fs::write(
        &deny_mkdir,
        r#"{"defaultAction":"SCMP_ACT_ALLOW","syscalls":[{"names":["mkdir","mkdirat"],"action":"SCMP_ACT_ERRNO","errnoRet":1}]}"#,
    )
    .unwrap();
    let mut defaults = serde_json::json!({"seccomp": {"profile_type": 0}});
    if apparmor {
        defaults["apparmor"] = serde_json::json!({"profile_type": 0});
    }
    let confined = checkpointed_counter(
        &setup,
        "confined",
        serde_json::json!({"linux": {"security_context": defaults}}),
        Some((attempt, total)),
    );
    // Each round tries a mkdir, which the profile denies.
    let probe = "i=0; while :; do if mkdir /tmp/m 2>/dev/null; then echo made; rmdir /tmp/m; \
                 else echo denied; fi; echo $i > /tmp/count; i=$((i+1)); sleep 0.1; done";
    let localhost = checkpointed_counter(
        &setup,
        "localhost",
        serde_json::json!({
            "command": ["sh", "-c", probe],
            "linux": {"security_context": {"seccomp": {"profile_type": 2,
                "localhost_ref": deny_mkdir.display().to_string()}}}
        }),
        Some((attempt, total)),
    );
    let _ = (confined.timings, localhost.timings);
    // The new containers ask for no profiles at all.
    let mut unconfined = serde_json::json!({"seccomp": {"profile_type": 1}});
    if apparmor {
        unconfined["apparmor"] = serde_json::json!({"profile_type": 1});
    }
    let restore = |c: &Counter, pod: &str| {
        let (pod, pod_json) = run_pod(&setup, pod);
        let mut config = restored_counter(
            &c.archive,
            serde_json::json!([{"container_path": "/data", "host_path": setup.dir.join("data")}]),
        );
        config["linux"] = serde_json::json!({"security_context": unconfined});
        let ctr = ok(&create(&setup, &pod, &pod_json, config));
        ok(&crictl(&socket, &["start", &ctr]));
        wait_running(&socket, &ctr);
        let n = log_lines(&socket, &ctr).len();
        log_grows_past(&socket, &ctr, n);
        ctr
    };

    let restored = restore(&confined, "confined-r");
    let pid = host_pid(&socket, &restored);
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    assert!(status.contains("Seccomp:\t2"), "{status}");
    if apparmor {
        let label = read_as_root(Path::new(&format!("/proc/{pid}/attr/current")));
        let label = String::from_utf8(label).unwrap();
        // CRIU's restorer sets the label after it gave the task its capabilities back: from
        // an unconfined podbag, the kernel makes that a stack (see podbag_default).
        let label = label.trim_end_matches(['\n', '\0']);
        assert!(podbag_default(label), "{label}");
    }
    // The keeper's signals reach the confined processes.
    ok(&crictl(&socket, &["stop", "-t", "1", &restored]));
    assert!(ok(&crictl(&socket, &["inspect", &restored])).contains("CONTAINER_EXITED"));

    let restored = restore(&localhost, "localhost-r");
    let pid = host_pid(&socket, &restored);
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    assert!(status.contains("Seccomp:\t2"), "{status}");
    let n = log_lines(&socket, &restored).len();
    log_grows_past(&socket, &restored, n + 5);
    let lines = log_lines(&socket, &restored);
    assert!(lines.iter().all(|l| l == "denied"), "{lines:?}");
    // An exec gets the new container's settings: no filter, so its mkdir works.
    ok(&crictl(
        &socket,
        &["exec", "-s", &restored, "mkdir", "/tmp/e"],
    ));
    ok(&crictl(&socket, &["stop", "-t", "1", &restored]));
    drop(setup);
}

/// Image volumes are external mounts at the checkpoint (a composefs one is mounted nowhere
/// on the host); a restore mounts the new container's image volumes for CRIU. Mounts with
/// propagation are refused on both sides.
#[test]
fn crictl_restores_image_volumes_from_the_new_container() {
    if !ready() || !criu_found() {
        return;
    }
    for sb in [
        Sandbox::new(),
        Sandbox::with_env("PODBAG_IMAGE_MOUNT", "hardlink"),
    ] {
        let method = sb
            .env
            .iter()
            .find(|(k, _)| k == "PODBAG_IMAGE_MOUNT")
            .map_or("default", |(_, v)| v.as_str())
            .to_string();
        let setup = start_in(sb);
        let socket = setup.serve.socket.clone();
        let vol = volume_image(&setup);
        let data =
            serde_json::json!({"container_path": "/data", "host_path": setup.dir.join("data")});
        let img = serde_json::json!({"container_path": "/img", "image": {"image": vol}});
        let c = checkpointed_counter(
            &setup,
            "t",
            serde_json::json!({"mounts": [data.clone(), img.clone()]}),
            None,
        );
        let tar = read_as_root(&c.archive);
        let podbag: serde_json::Value =
            serde_json::from_slice(&tar_file(&tar, "podbag.json")).unwrap();
        assert!(
            podbag["mounts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["key"] == "/img" && m["from_spec"] == true),
            "{method}: {podbag}"
        );

        let (pod2, pod2_json) = run_pod(&setup, "t2");
        // The archive has no image: the new container must name one.
        let refused = create(
            &setup,
            &pod2,
            &pod2_json,
            restored_counter(&c.archive, serde_json::json!([data.clone()])),
        );
        assert!(!refused.status.success(), "{method}");
        assert!(
            stderr(&refused).contains("needs mounts at: /img"),
            "{method}: {}",
            stderr(&refused)
        );
        // A restored mount is a private copy: propagation is refused.
        let mut shared = data.clone();
        shared["propagation"] = 2.into();
        let mut config = restored_counter(&c.archive, serde_json::json!([shared, img.clone()]));
        config["linux"] = serde_json::json!({"security_context": {"privileged": true}});
        let refused = create(&setup, &pod2, &pod2_json, config);
        assert!(!refused.status.success(), "{method}");
        assert!(
            stderr(&refused).contains("/data has propagation"),
            "{method}: {}",
            stderr(&refused)
        );

        let restored = ok(&create(
            &setup,
            &pod2,
            &pod2_json,
            restored_counter(&c.archive, serde_json::json!([data.clone(), img.clone()])),
        ));
        ok(&crictl(&socket, &["start", &restored]));
        wait_running(&socket, &restored);
        let n = log_lines(&socket, &restored).len();
        log_grows_past(&socket, &restored, n);
        let exec = |cmd: &str| {
            stdout(&crictl(
                &socket,
                &["exec", "-s", &restored, "sh", "-c", cmd],
            ))
        };
        assert_eq!(exec("cat /img/data/hello.txt"), "hello", "{method}");
        let touched = exec("touch /img/x 2>&1; echo rc=$?");
        assert!(
            touched.contains("Read-only file system"),
            "{method}: {touched}"
        );
        let line = exec("grep ' /img ' /proc/mounts");
        assert!(
            line.contains("ro,") && line.contains("noexec"),
            "{method}: {line}"
        );
        // The restore mounted the image in a mount namespace of its own: not on the host.
        assert!(!mounted(&format!("{restored}/restore-images")), "{method}");
        ok(&crictl(&socket, &["stop", "-t", "1", &restored]));
        ok(&crictl(&socket, &["rm", &restored]));

        if method == "default" {
            // A mount that receives the host's mounts cannot be checkpointed.
            let mut slave = data.clone();
            slave["propagation"] = 1.into();
            let ctr = ok(&create(
                &setup,
                &c.pod,
                &c.pod_json,
                serde_json::json!({
                    "metadata": {"name": "slave"},
                    "image": {"image": setup.image},
                    "command": ["sleep", "300"],
                    "log_path": "slave/0.log",
                    "mounts": [slave],
                }),
            ));
            ok(&crictl(&socket, &["start", &ctr]));
            let refused = crictl(
                &socket,
                &[
                    "checkpoint",
                    &format!("--export={}", setup.dir.join("slave.tar").display()),
                    &ctr,
                ],
            );
            assert!(!refused.status.success());
            let err = stderr(&refused);
            assert!(
                err.contains("Unimplemented") && err.contains("/data has propagation"),
                "{err}"
            );
        }
        drop(setup);
    }
}

/// runc and crun have a checkpoint of their own: podbag refuses both sides for the
/// containers of an `oci` handler, and names the handler.
#[test]
fn crictl_refuses_checkpoints_with_an_oci_runtime() {
    if !ready() || !criu_found() {
        return;
    }
    let Some((setup, _, _)) = start_oci(Sandbox::new()) else {
        return;
    };
    let socket = setup.serve.socket.clone();
    let source_archive = checkpointed_sleeper(&setup);
    let (pod, pod_json) = pod_on(&setup, "runc", "oci-1", |c| {
        c["metadata"]["name"] = "oci".into();
    });
    let ctr = ok(&create(
        &setup,
        &pod,
        &pod_json,
        oci_ctr(&setup.image, "first", &["sleep", "300"], false),
    ));
    ok(&crictl(&socket, &["start", &ctr]));
    let archive = setup.dir.join("oci.tar");
    let refused = crictl(
        &socket,
        &[
            "checkpoint",
            &format!("--export={}", archive.display()),
            &ctr,
        ],
    );
    assert!(!refused.status.success());
    let err = stderr(&refused);
    assert!(
        err.contains("Unimplemented") && err.contains("runtime handler \"runc\""),
        "{err}"
    );
    assert!(!archive.exists());
    assert!(ok(&crictl(&socket, &["inspect", &ctr])).contains("CONTAINER_RUNNING"));
    let refused = create(
        &setup,
        &pod,
        &pod_json,
        restored_counter(
            &source_archive,
            serde_json::json!([{"container_path": "/data", "host_path": setup.dir.join("data")}]),
        ),
    );
    assert!(!refused.status.success());
    let err = stderr(&refused);
    assert!(err.contains("runtime handler \"runc\""), "{err}");
    ok(&crictl(&socket, &["stop", "-t", "1", &ctr]));
    drop(setup);
}

/// A pod with `hostUsers: false`: CRIU would not keep the pod's user namespace and its
/// idmapped mounts, so both sides are refused.
#[test]
fn crictl_refuses_checkpoints_in_user_namespace_pods() {
    if !ready() || !criu_found() {
        return;
    }
    let setup = start_userns(Sandbox::new(), &[]);
    let socket = setup.serve.socket.clone();
    let source_archive = checkpointed_sleeper(&setup);
    std::fs::create_dir_all(setup.dir.join("logs/sleeper")).unwrap();
    // A PID namespace per container, as a checkpoint needs.
    let (out, pod_json) = runp_userns(&setup, "", "u", 1);
    let pod = ok(&out);
    let ctr = ok(&create(
        &setup,
        &pod,
        &pod_json,
        serde_json::json!({
            "metadata": {"name": "sleeper"},
            "image": {"image": setup.image},
            "command": ["sleep", "300"],
            "log_path": "sleeper/0.log",
        }),
    ));
    ok(&crictl(&socket, &["start", &ctr]));
    let refused = crictl(
        &socket,
        &[
            "checkpoint",
            &format!("--export={}", setup.dir.join("userns.tar").display()),
            &ctr,
        ],
    );
    assert!(!refused.status.success());
    let err = stderr(&refused);
    assert!(
        err.contains("Unimplemented") && err.contains("hostUsers: false"),
        "{err}"
    );
    assert!(ok(&crictl(&socket, &["inspect", &ctr])).contains("CONTAINER_RUNNING"));
    // The kubelet maps the IDs of a pod's volumes into its user namespace.
    let refused = create(
        &setup,
        &pod,
        &pod_json,
        restored_counter(
            &source_archive,
            serde_json::json!([{"container_path": "/data", "host_path": setup.dir.join("data"),
                                "uid_mappings": userns_range(), "gid_mappings": userns_range()}]),
        ),
    );
    assert!(!refused.status.success());
    let err = stderr(&refused);
    assert!(err.contains("hostUsers: false"), "{err}");
    ok(&crictl(&socket, &["stop", "-t", "1", &ctr]));
    drop(setup);
}

#[cfg(target_os = "linux")]
mod cri_grpc_client_tests {
    use super::*;
    use prost::Message;

    fn sample_checkpoint_request() -> podbag::cri::pb::CheckpointContainerRequest {
        podbag::cri::pb::CheckpointContainerRequest {
            container_id: "ctr-1".to_string(),
            location: "/tmp/ckpt.tar".to_string(),
            timeout: 120,
        }
    }

    fn spawn_mock_h2_server<F, Fut>(
        handler: F,
    ) -> (
        tempfile::TempDir,
        String,
        std::sync::mpsc::Receiver<()>,
        std::thread::JoinHandle<()>,
    )
    where
        F: FnOnce(h2::RecvStream, h2::server::SendResponse<bytes::Bytes>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(err) => panic!("failed to create tempdir for mock CRI server: {err}"),
        };
        let socket_path = dir.path().join("mock-cri.sock");
        let socket_str = match socket_path.to_str() {
            Some(s) => s.to_string(),
            None => panic!("mock CRI socket path is not valid UTF-8: {socket_path:?}"),
        };
        let std_listener = match std::os::unix::net::UnixListener::bind(&socket_path) {
            Ok(listener) => listener,
            Err(err) => panic!("failed to bind mock CRI socket {socket_str}: {err}"),
        };
        if let Err(err) = std_listener.set_nonblocking(true) {
            panic!("failed to set mock CRI socket nonblocking: {err}");
        }
        let (closed_tx, closed_rx) = std::sync::mpsc::channel();

        let handle = std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => panic!("failed to build tokio runtime for mock CRI server: {err}"),
            };
            rt.block_on(async move {
                let listener = match tokio::net::UnixListener::from_std(std_listener) {
                    Ok(listener) => listener,
                    Err(err) => panic!("failed to adopt mock CRI listener into tokio: {err}"),
                };
                let (io, _) = match listener.accept().await {
                    Ok(accepted) => accepted,
                    Err(err) => panic!("mock CRI server failed to accept connection: {err}"),
                };
                let mut conn = match h2::server::handshake(io).await {
                    Ok(conn) => conn,
                    Err(err) => panic!("mock CRI server HTTP/2 handshake failed: {err}"),
                };
                if let Some(Ok((req, respond))) = conn.accept().await {
                    let (_parts, body) = req.into_parts();
                    let h = tokio::spawn(handler(body, respond));
                    while conn.accept().await.is_some() {}
                    let _ = closed_tx.send(());
                    h.abort();
                }
            });
        });
        (dir, socket_str, closed_rx, handle)
    }

    fn join_server(server: std::thread::JoinHandle<()>) {
        if let Err(payload) = server.join() {
            panic!("mock CRI server thread panicked: {payload:?}");
        }
    }

    #[test]
    fn cri_grpc_rejects_non_200_http_status() {
        let (_dir, sock, _closed, server) =
            spawn_mock_h2_server(|mut body, mut respond| async move {
                while let Some(Ok(_)) = body.data().await {}
                let resp = match http::Response::builder()
                    .status(http::StatusCode::UNSUPPORTED_MEDIA_TYPE)
                    .body(())
                {
                    Ok(resp) => resp,
                    Err(err) => panic!("failed to build HTTP 415 response: {err}"),
                };
                let _ = respond.send_response(resp, true);
            });
        let err = match cri_call_unix(
            &sock,
            "RuntimeService/CheckpointContainer",
            &sample_checkpoint_request(),
            Some(Duration::from_secs(5)),
        ) {
            Ok(payload) => panic!(
                "expected HTTP 415 error, got Ok payload of {} bytes",
                payload.len()
            ),
            Err(err) => err,
        };
        assert!(err.contains("415"), "expected HTTP 415 error, got: {err}");
        join_server(server);
    }

    #[test]
    fn cri_grpc_rejects_missing_grpc_status() {
        let (_dir, sock, _closed, server) =
            spawn_mock_h2_server(|mut body, mut respond| async move {
                while let Some(Ok(_)) = body.data().await {}
                let resp = match http::Response::builder()
                    .status(http::StatusCode::OK)
                    .header("content-type", "application/grpc")
                    .body(())
                {
                    Ok(resp) => resp,
                    Err(err) => panic!("failed to build HTTP 200 response: {err}"),
                };
                let mut send = match respond.send_response(resp, false) {
                    Ok(send) => send,
                    Err(err) => panic!("failed to send HTTP 200 response headers: {err}"),
                };
                let framed = podbag::cri::grpc::frame(
                    &podbag::cri::pb::CheckpointContainerResponse {}.encode_to_vec(),
                );
                if let Err(err) = send.send_data(bytes::Bytes::from(framed), true) {
                    panic!("failed to send framed gRPC payload: {err}");
                }
            });
        let err = match cri_call_unix(
            &sock,
            "RuntimeService/CheckpointContainer",
            &sample_checkpoint_request(),
            Some(Duration::from_secs(5)),
        ) {
            Ok(payload) => panic!(
                "expected missing grpc-status error, got Ok payload of {} bytes",
                payload.len()
            ),
            Err(err) => err,
        };
        assert!(
            err.contains("missing grpc-status"),
            "expected missing grpc-status error, got: {err}"
        );
        join_server(server);
    }

    #[test]
    fn cri_grpc_rejects_missing_response_message() {
        let (_dir, sock, _closed, server) =
            spawn_mock_h2_server(|mut body, mut respond| async move {
                while let Some(Ok(_)) = body.data().await {}
                let resp = match http::Response::builder()
                    .status(http::StatusCode::OK)
                    .header("content-type", "application/grpc")
                    .header("grpc-status", "0")
                    .body(())
                {
                    Ok(resp) => resp,
                    Err(err) => panic!("failed to build trailers-only response: {err}"),
                };
                let _ = respond.send_response(resp, true);
            });
        let err = match cri_call_unix(
            &sock,
            "RuntimeService/CheckpointContainer",
            &sample_checkpoint_request(),
            Some(Duration::from_secs(5)),
        ) {
            Ok(payload) => panic!(
                "expected missing response message error, got Ok payload of {} bytes",
                payload.len()
            ),
            Err(err) => err,
        };
        assert!(
            err.contains("invalid gRPC response message"),
            "expected invalid gRPC response message error, got: {err}"
        );
        join_server(server);
    }

    #[test]
    fn cri_grpc_decodes_percent_encoded_grpc_message() {
        let (_dir, sock, _closed, server) =
            spawn_mock_h2_server(|mut body, mut respond| async move {
                while let Some(Ok(_)) = body.data().await {}
                let encoded = podbag::cri::grpc::percent_encode("CRIU failed\nline 2 (100% done)");
                let resp = match http::Response::builder()
                    .status(http::StatusCode::OK)
                    .header("content-type", "application/grpc")
                    .header("grpc-status", "13")
                    .header("grpc-message", encoded)
                    .body(())
                {
                    Ok(resp) => resp,
                    Err(err) => panic!("failed to build gRPC status 13 response: {err}"),
                };
                let _ = respond.send_response(resp, true);
            });
        let err = match cri_call_unix(
            &sock,
            "RuntimeService/CheckpointContainer",
            &sample_checkpoint_request(),
            Some(Duration::from_secs(5)),
        ) {
            Ok(payload) => panic!(
                "expected gRPC status 13 error, got Ok payload of {} bytes",
                payload.len()
            ),
            Err(err) => err,
        };
        assert!(
            err.contains("gRPC status 13") && err.contains("CRIU failed\nline 2 (100% done)"),
            "expected decoded grpc-message, got: {err}"
        );
        join_server(server);
    }

    #[test]
    fn cri_grpc_timeout_cancels_in_flight_connection() {
        let (_dir, sock, closed_rx, server) =
            spawn_mock_h2_server(|mut body, _respond| async move {
                while let Some(Ok(_)) = body.data().await {}
                // Hold stream open without replying until the client cancels the connection.
                std::future::pending::<()>().await;
            });
        let started = Instant::now();
        let err = match cri_call_unix(
            &sock,
            "RuntimeService/CheckpointContainer",
            &sample_checkpoint_request(),
            Some(Duration::from_millis(150)),
        ) {
            Ok(payload) => panic!(
                "expected client deadline timeout error, got Ok payload of {} bytes",
                payload.len()
            ),
            Err(err) => err,
        };
        assert!(
            err.contains("client deadline"),
            "expected client deadline error, got: {err}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "timeout took too long: {:?}",
            started.elapsed()
        );
        if let Err(err) = closed_rx.recv_timeout(Duration::from_secs(2)) {
            panic!("server did not observe connection close after client timeout: {err}");
        }
        join_server(server);
    }

    #[test]
    fn cri_grpc_accepts_valid_checkpoint_response() {
        let (_dir, sock, _closed, server) =
            spawn_mock_h2_server(|mut body, mut respond| async move {
                while let Some(Ok(_)) = body.data().await {}
                let resp = match http::Response::builder()
                    .status(http::StatusCode::OK)
                    .header("content-type", "application/grpc")
                    .body(())
                {
                    Ok(resp) => resp,
                    Err(err) => panic!("failed to build valid HTTP 200 response: {err}"),
                };
                let mut send = match respond.send_response(resp, false) {
                    Ok(send) => send,
                    Err(err) => panic!("failed to send valid HTTP 200 response headers: {err}"),
                };
                let framed = podbag::cri::grpc::frame(
                    &podbag::cri::pb::CheckpointContainerResponse {}.encode_to_vec(),
                );
                if let Err(err) = send.send_data(bytes::Bytes::from(framed), false) {
                    panic!("failed to send valid gRPC payload: {err}");
                }
                let mut trailers = http::HeaderMap::new();
                trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
                if let Err(err) = send.send_trailers(trailers) {
                    panic!("failed to send grpc-status trailers: {err}");
                }
            });
        let payload = match cri_call_unix(
            &sock,
            "RuntimeService/CheckpointContainer",
            &sample_checkpoint_request(),
            Some(Duration::from_secs(5)),
        ) {
            Ok(payload) => payload,
            Err(err) => panic!("expected valid CheckpointContainer response, got error: {err}"),
        };
        if let Err(err) = podbag::cri::pb::CheckpointContainerResponse::decode(&payload[..]) {
            panic!("failed to decode CheckpointContainerResponse: {err}");
        }
        join_server(server);
    }

    #[test]
    fn cri_grpc_staged_dump_log_distinguishes_missing_from_other_errors() {
        use std::os::unix::process::ExitStatusExt;

        let ok_out = std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: b"line 1\nline 2\n".to_vec(),
            stderr: Vec::new(),
        };
        assert_eq!(format_staged_dump_log(Ok(ok_out)), "line 1\nline 2");

        let empty_out = std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        assert_eq!(
            format_staged_dump_log(Ok(empty_out)),
            "(staged dump.log is empty)"
        );

        let missing_out = std::process::Output {
            status: std::process::ExitStatus::from_raw(1 << 8),
            stdout: Vec::new(),
            stderr: b"tail: cannot open '/tmp/dump.log' for reading: No such file or directory\n"
                .to_vec(),
        };
        assert!(
            format_staged_dump_log(Ok(missing_out)).contains("removed with the staging directory")
        );

        let sudo_prompt = std::process::Output {
            status: std::process::ExitStatus::from_raw(1 << 8),
            stdout: Vec::new(),
            stderr: b"sudo: a password is required\n".to_vec(),
        };
        let sudo_msg = format_staged_dump_log(Ok(sudo_prompt));
        assert!(
            sudo_msg.contains("exit"),
            "expected exit status: {sudo_msg}"
        );
        assert!(
            sudo_msg.contains("sudo: a password is required"),
            "expected sudo stderr: {sudo_msg}"
        );
        assert!(!sudo_msg.contains("removed with the staging directory"));

        let spawn_err = format_staged_dump_log(Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "permission denied",
        )));
        assert!(spawn_err.contains("permission denied"));
        assert!(!spawn_err.contains("removed with the staging directory"));
    }
}
