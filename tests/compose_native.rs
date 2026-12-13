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
        .env_remove("COMPOSE_FILE")
        .env_remove("COMPOSE_PROJECT_NAME")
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
        (
            "{a: {build: {unsupported: true}}}",
            "unknown field `unsupported`",
        ),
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
            "{a: {image: alpine, command: '${PODBAG_452_ABSENT:?set this}'}}",
            "set this",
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
    assert!(String::from_utf8_lossy(&out.stdout).contains("Build and run"));
    let out = cmd.env("PROBE", "0").output()?;
    assert_eq!(out.status.code(), Some(23));
    assert_eq!(out.stdout, b"--help\n");
    let out = cmd.env("PODBAG_COMPOSE_PROVIDER", "native").output()?;
    assert!(out.status.success());
    Ok(())
}

fn fixture(files: &[(&str, &str)]) -> std::io::Result<tempfile::TempDir> {
    let dir = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(error) => return Err(error),
    };
    for (name, content) in files {
        match fs::write(dir.path().join(name), content) {
            Ok(()) => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(dir)
}

#[test]
fn interpolate_before_merging_and_preserve_yaml_types() -> Result {
    let dir = match fixture(&[
        (".env", "COLOR=red\nMESSAGE=from-file\n"),
        (
            "compose.yaml",
            r#"
services:
  web:
    build: ./app
    environment: [COLOR=old, KEEP=yes]
    command: [old]
    volumes: [data:/srv, cache:/cache]
    ports: ["8000:80"]
volumes: {data: {}, cache: {}}
"#,
        ),
        (
            "compose.override.yml",
            r#"
services:
  web:
    build:
      args: ["MESSAGE=${MESSAGE:?required}"]
    environment:
      COLOR: $COLOR
      DOLLAR: $$HOME
      WORD: ${UNSET_452:-${EMPTY_452:-nested}}
      EMPTY: "${EMPTY_452-default}"
      ALT: "${EMPTY_452+set}${EMPTY_452:+not-empty}"
    command: [echo, "${COLOR:-${UNSET_452:?unused}}"]
    volumes: [cache:/srv:ro]
    ports: ["8000:80", "9000:90"]
"#,
        ),
    ]) {
        Ok(dir) => dir,
        Err(error) => return Err(error.into()),
    };
    let out = match compose(dir.path())
        .args(["-p", "demo", "config"])
        .env("COLOR", "blue: [literal]")
        .env("EMPTY_452", "")
        .env_remove("UNSET_452")
        .env_remove("MESSAGE")
        .output()
    {
        Ok(out) => out,
        Err(error) => return Err(error.into()),
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = match yaml_serde::from_slice::<serde_json::Value>(&out.stdout) {
        Ok(doc) => doc,
        Err(error) => return Err(error.into()),
    };
    let expected = serde_json::json!({
        "build": {"context":"./app", "args":{"MESSAGE":"from-file"}},
        "environment": {"COLOR":"blue: [literal]", "KEEP":"yes", "DOLLAR":"$HOME",
            "WORD":"nested", "EMPTY":"", "ALT":"set"},
        "command":["echo","blue: [literal]"],
        "volumes":["cache:/srv:ro","cache:/cache"],
        "ports":["8000:80","9000:90"]
    });
    assert_eq!(doc.pointer("/services/web"), Some(&expected));
    Ok(())
}

#[test]
fn build_uses_merged_arguments_and_propagates_failure() -> Result {
    let dir = match fixture(&[
        (
            "first.yml",
            "services: {api: {build: ./src}, other: {build: .}}",
        ),
        (
            "last.yml",
            r#"services:
  api:
    build:
      dockerfile: Containerfile
      args: {GREETING: "${HELLO_452}"}
      target: production
      network: none
"#,
        ),
        ("first.env", "HELLO_452=first\n"),
        ("last.env", "HELLO_452=last value\n"),
        ("builder", "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit 17\n"),
    ]) {
        Ok(dir) => dir,
        Err(error) => return Err(error.into()),
    };
    let builder = dir.path().join("builder");
    match fs::set_permissions(&builder, fs::Permissions::from_mode(0o755)) {
        Ok(()) => (),
        Err(error) => return Err(error.into()),
    }
    let mut cmd = compose(dir.path());
    cmd.env("PODBAG_BIN", builder)
        .env_remove("HELLO_452")
        .args([
            "-p",
            "demo",
            "-f",
            "first.yml",
            "-f",
            "last.yml",
            "--env-file",
            "first.env",
            "--env-file",
            "last.env",
        ]);
    let out = match cmd.args(["build", "--no-cache", "--pull", "api"]).output() {
        Ok(out) => out,
        Err(error) => return Err(error.into()),
    };
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("build for api failed") && stderr.contains("17"),
        "{stderr}"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.starts_with("build\n--tag\ndemo-api\n--file\n"),
        "{stdout}"
    );
    assert!(stdout.contains("/src/Containerfile\n--build-arg\nGREETING=last value\n--target\nproduction\n--network\nnone\n--no-cache\n--pull\n"), "{stdout}");
    assert!(stdout.ends_with("/src\n"), "{stdout}");
    Ok(())
}

#[test]
fn reject_invalid_input_before_an_override_can_hide_it() -> Result {
    let dir = match fixture(&[
        (
            "base.yaml",
            "services: {app: {image: '${IMAGE_452:?image required}'}}",
        ),
        ("dev.yaml", "services: {app: {image: alpine}}"),
    ]) {
        Ok(dir) => dir,
        Err(error) => return Err(error.into()),
    };
    let out = match compose(dir.path())
        .env("COMPOSE_FILE", "base.yaml:dev.yaml")
        .env_remove("IMAGE_452")
        .arg("config")
        .output()
    {
        Ok(out) => out,
        Err(error) => return Err(error.into()),
    };
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        error.contains("base.yaml") && error.contains("image required"),
        "{error}"
    );
    Ok(())
}
