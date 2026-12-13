#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn compose(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_podbag"));
    command
        .current_dir(dir)
        .arg("compose")
        .env("PATH", dir)
        .env("PODBAG_COMPOSE_PROVIDER", "native")
        .env("PODBAG_MAC_HOME", dir)
        .env("PODBAG_RUNTIME_DIR", dir)
        .env("DOCKER_CONTEXT", "elsewhere")
        .env("DOCKER_HOST", "tcp://127.0.0.1:1")
        .env("DOCKER_TLS_VERIFY", "1");
    command
}

#[test]
fn config_discovers_the_parent_file_and_orders_services_offline() -> Result {
    let dir = tempfile::tempdir()?;
    let child = dir.path().join("src");
    fs::create_dir(&child)?;
    fs::write(
        dir.path().join("compose.yml"),
        "
services:
  app:
    image: alpine
    command: [sleep, 60]
    ports: [80]
    environment: {COUNT: 2, DEBUG: false}
    depends_on: [db]
  db:
    image: postgres
",
    )?;
    let out = compose(&child)
        .args(["-p", "test", "config", "--services"])
        .output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"db\napp\n");
    Ok(())
}

#[test]
fn invalid_files_fail_before_engine_startup() -> Result {
    let dir = tempfile::tempdir()?;
    for (services, reason) in [
        ("{}", "no services"),
        ("{a: {build: .}}", "unknown field `build`"),
        (
            "{a: {image: busybox, depends_on: [b]}}",
            "unknown service b",
        ),
        ("{a: {image: busybox, depends_on: [a]}}", "dependency cycle"),
        (
            "{a: {image: busybox, networks: [missing]}}",
            "unknown network",
        ),
        (
            "{a: {image: busybox, volumes: [data:/srv]}}",
            "unknown volume",
        ),
        ("{a: {image: alpine, ports: ['65536:80']}}", "invalid port"),
        (
            "{a: {image: alpine, command: '$VAR'}}",
            "variable interpolation",
        ),
    ] {
        fs::write(dir.path().join("test.yml"), format!("services: {services}"))?;
        let out = compose(dir.path())
            .args(["-p", "test", "-f", "test.yml", "up", "-d"])
            .output()?;
        assert_eq!(out.status.code(), Some(1));
        let err = String::from_utf8(out.stderr)?;
        assert!(err.contains(reason), "{services}: {err}");
    }
    Ok(())
}

#[test]
fn auto_selection_falls_back_only_before_running_a_project() -> Result {
    let dir = tempfile::tempdir()?;
    let docker = dir.path().join("docker");
    fs::write(
        &docker,
        r#"#!/bin/sh
[ "$1" = --host ] && [ "$3" = compose ] || exit 90
case "$2" in unix://*/docker.sock) ;; *) exit 91 ;; esac
[ -z "$DOCKER_HOST$DOCKER_CONTEXT$DOCKER_TLS_VERIFY" ] || exit 92
if [ "$4" = version ]; then exit "$PROBE"; fi
echo "$4"
exit 23
"#,
    )?;
    fs::set_permissions(&docker, fs::Permissions::from_mode(0o755))?;
    let mut cmd = compose(dir.path());
    cmd.env_remove("PODBAG_COMPOSE_PROVIDER").env("PROBE", "1");
    let out = cmd.arg("--help").output()?;
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout)?.contains("image-based"));
    let out = cmd.env("PROBE", "0").output()?;
    assert_eq!(out.status.code(), Some(23));
    assert_eq!(out.stdout, b"--help\n");
    let out = cmd.env("PODBAG_COMPOSE_PROVIDER", "native").output()?;
    assert!(out.status.success());
    Ok(())
}
