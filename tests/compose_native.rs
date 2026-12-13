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
        .env_remove("COMPOSE_PROFILES")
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
            "{a: {image: alpine, profiles: ['-bad']}}",
            "invalid profile",
        ),
        ("{a: {image: alpine, env_file: missing.env}}", "missing.env"),
        (
            "{a: {image: alpine, env_file: [{path: ., required: false}]}}",
            "service a",
        ),
        (
            "{a: {image: alpine, depends_on: [b]}, b: {image: alpine, profiles: [dev]}}",
            "dependency b is disabled",
        ),
        (
            "{a: {build: 'https://example.org/app.git#main:../outside'}}",
            "Git subdirectory",
        ),
        (
            "{a: {build: {context: 'https://example.org/a.tar', dockerfile: /outside}}}",
            "inside the remote context",
        ),
        (
            "{a: {build: 'ftp://example.org/a.tar'}}",
            "unsupported build context",
        ),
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

fn builder(dir: &Path) -> std::io::Result<Command> {
    let path = dir.join("builder");
    match fs::set_permissions(&path, fs::Permissions::from_mode(0o755)) {
        Ok(()) => (),
        Err(error) => return Err(error),
    }
    let mut cmd = compose(dir);
    cmd.env("PODBAG_BIN", path);
    Ok(cmd)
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
    let mut cmd = match builder(dir.path()) {
        Ok(cmd) => cmd,
        Err(error) => return Err(error.into()),
    };
    cmd.env_remove("HELLO_452").args([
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

#[test]
fn profiles_filter_services_before_loading_environment_files() -> Result {
    let dir = match fixture(&[
        (
            "compose.yml",
            r#"
services:
  app: {image: alpine}
  debug: {image: alpine, profiles: [dev, tools]}
  jobs: {image: alpine, profiles: [ci], env_file: ci.env}
"#,
        ),
        ("ci.env", "MODE=ci"),
    ]) {
        Ok(dir) => dir,
        Err(error) => return Err(error.into()),
    };
    for (profiles, args, expected) in [
        ("", &["config", "--profiles"][..], "ci\ndev\ntools\n"),
        ("", &["config", "--services"], "app\n"),
        ("tools,ci", &["config", "--services"], "app\ndebug\njobs\n"),
        (
            "ci",
            &["--profile", "dev", "config", "--services"],
            "app\ndebug\n",
        ),
        (
            "",
            &[
                "--profile",
                "tools",
                "--profile",
                "ci",
                "config",
                "--services",
            ],
            "app\ndebug\njobs\n",
        ),
        (
            "",
            &["--profile", "*", "config", "--services"],
            "app\ndebug\njobs\n",
        ),
    ] {
        let out = match compose(dir.path())
            .env("COMPOSE_PROFILES", profiles)
            .args(args)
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
        assert_eq!(out.stdout, expected.as_bytes());
    }
    Ok(())
}

#[test]
fn service_environment_is_scoped_and_ordered_across_overrides() -> Result {
    let dir = match fixture(&[
        (".env", "PROJECT_452=project\nCOMPOSE_PROFILES=dev\n"),
        (
            "compose.yml",
            r#"
services:
  app:
    profiles: [dev]
    env_file: first.env
    environment: [EMPTY=, MODE=explicit, UNSET_452]
  other: {image: alpine, env_file: other.env}
  skipped: {image: alpine, profiles: [ci], env_file: missing.env}
"#,
        ),
        (
            "compose.override.yaml",
            r#"
services:
  app:
    image: alpine
    env_file: [{path: absent, required: false}, second.env, {path: raw.env, format: raw}]
"#,
        ),
        (
            "first.env",
            "MODE=first\nEMPTY=old\nCOLOR_452=red\nDROP=1\nUNSET_452=old\n",
        ),
        (
            "second.env",
            "COLOR_452=blue\nMSG=$PROJECT_452-$COLOR_452\nMODE=last\nDROP\n",
        ),
        ("raw.env", "RAW=\"$COLOR_452\" # keep\n"),
        ("other.env", "OTHER=$PROJECT_452\n"),
    ]) {
        Ok(dir) => dir,
        Err(error) => return Err(error.into()),
    };
    let child = dir.path().join("child");
    match fs::create_dir(&child) {
        Ok(()) => (),
        Err(error) => return Err(error.into()),
    }
    let out = match compose(&child)
        .env_remove("UNSET_452")
        .env_remove("PROJECT_452")
        .arg("config")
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
    let expected = serde_json::json!({"EMPTY":"","MODE":"explicit","COLOR_452":"blue",
        "MSG":"project-blue","UNSET_452":null,"RAW":"\"$COLOR_452\" # keep"});
    assert_eq!(doc.pointer("/services/app/environment"), Some(&expected));
    assert_eq!(
        doc.pointer("/services/other/environment"),
        Some(&serde_json::json!({"OTHER":"project"}))
    );
    assert!(doc.pointer("/services/app/env_file").is_none());
    assert!(doc.pointer("/services/skipped").is_none());
    Ok(())
}

#[test]
fn explicit_build_fetches_only_the_requested_git_tree_and_checks_git_exit() -> Result {
    let dir = match fixture(&[
        (
            "compose.yml",
            r#"
name: test
services:
  app:
    build:
      context: https://example.org/repo.git#v2:src
      dockerfile: ci/Containerfile
    profiles: [dev]
  sibling: {build: ., profiles: [dev], env_file: missing.env}
"#,
        ),
        ("builder", "#!/bin/sh\nprintf '%s\\n' \"$*\"\n/bin/cat\n"),
        (
            "git",
            r#"#!/bin/sh
[ "$1" = -c ] && shift 2
case "$1" in
  init|reset|ls-tree) exit 0 ;;
  remote) [ "$*" = "remote add origin https://example.org/repo.git" ] ;;
  fetch)
    case "$*" in
      *" -- origin v2") exit "$FETCH_STATUS" ;;
      *) exit 92 ;;
    esac ;;
  archive) printf '%s\n' "$*"; exit "$ARCHIVE_STATUS" ;;
  *) exit 93 ;;
esac
"#,
        ),
    ]) {
        Ok(dir) => dir,
        Err(error) => return Err(error.into()),
    };
    match fs::set_permissions(dir.path().join("git"), fs::Permissions::from_mode(0o755)) {
        Ok(()) => (),
        Err(error) => return Err(error.into()),
    }
    let mut cmd = match builder(dir.path()) {
        Ok(cmd) => cmd,
        Err(error) => return Err(error.into()),
    };
    cmd.args(["build", "app"])
        .env("FETCH_STATUS", "0")
        .env("ARCHIVE_STATUS", "0");
    let out = match cmd.output() {
        Ok(out) => out,
        Err(error) => return Err(error.into()),
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        out.stdout,
        b"build --tag test-app --file ci/Containerfile -\narchive --format=tar HEAD:src\n"
    );
    for (fetch, archive, reason) in [
        ("19", "0", "git fetch failed"),
        ("0", "19", "git archive failed"),
    ] {
        let out = match cmd
            .env("FETCH_STATUS", fetch)
            .env("ARCHIVE_STATUS", archive)
            .output()
        {
            Ok(out) => out,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains(reason) && error.contains("19"), "{error}");
    }
    Ok(())
}

#[test]
fn http_context_reaches_the_builder_only_after_a_successful_download() -> Result {
    use std::time::Duration;
    use tiny_http::{Response, Server};

    let dir = match fixture(&[
        (
            "compose.yml",
            "name: test\nservices: {web: {build: '$URL_452'}}",
        ),
        ("builder", "#!/bin/sh\nprintf '%s\\n' \"$*\"\n/bin/cat\n"),
    ]) {
        Ok(dir) => dir,
        Err(error) => return Err(error.into()),
    };
    let mut cmd = match builder(dir.path()) {
        Ok(cmd) => cmd,
        Err(error) => return Err(error.into()),
    };
    cmd.arg("build")
        .env_remove("HTTP_PROXY")
        .env_remove("http_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy");
    for (status, body, failure) in [
        (200, "FROM scratch\n", None),
        (200, "", Some("empty HTTP build context")),
        (404, "missing", Some("404")),
    ] {
        let server = match Server::http("127.0.0.1:0") {
            Ok(server) => server,
            Err(error) => return Err(error),
        };
        cmd.env(
            "URL_452",
            format!("http://{}/Dockerfile", server.server_addr()),
        );
        let serve = move || match server.recv_timeout(Duration::from_secs(10)) {
            Ok(Some(request)) => {
                request.respond(Response::from_string(body).with_status_code(status))
            }
            Ok(None) => Err(std::io::Error::other("no request for the build context")),
            Err(error) => Err(error),
        };
        let worker = match std::thread::Builder::new().spawn(serve) {
            Ok(worker) => worker,
            Err(error) => return Err(error.into()),
        };
        let output = cmd.output();
        match worker.join() {
            Ok(Ok(())) => (),
            Ok(Err(error)) => return Err(error.into()),
            Err(_) => return Err("HTTP fixture failed".into()),
        }
        let out = match output {
            Ok(out) => out,
            Err(error) => return Err(error.into()),
        };
        let stderr = String::from_utf8_lossy(&out.stderr);
        match failure {
            Some(message) => {
                assert_eq!(out.status.code(), Some(1));
                assert!(out.stdout.is_empty());
                assert!(
                    stderr.contains("context for web") && stderr.contains(message),
                    "{stderr}"
                );
            }
            None => {
                assert!(out.status.success(), "{stderr}");
                assert_eq!(out.stdout, b"build --tag test-web -\nFROM scratch\n");
            }
        }
    }
    Ok(())
}

#[test]
fn git_context_uses_pinned_nested_modules_and_skips_unrelated_repositories() -> Result {
    let dir = match fixture(&[
        (
            "compose.yml",
            "name: test\nservices: {app: {build: 'ssh://fixture/app.git#v1:$SCOPE'}}",
        ),
        ("builder", "#!/bin/sh\n/bin/cat\n"),
        (
            "ssh",
            r#"case "$*" in
  *"'/app.git'") repo=app ;;
  *"'/lib.git'") repo=lib ;;
  *"'/leaf.git'") repo=leaf ;;
  *) exit 88 ;;
esac
exec git upload-pack "$FIXTURE/$repo"
"#,
        ),
        (
            "setup",
            r#"set -eu
unset GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_OBJECT_DIRECTORY
for name in leaf lib app; do
    git init -q --template= "$name"
done
cd leaf
echo pinned > message
echo "hidden export-ignore" > .gitattributes
echo hidden > hidden
git add .
git commit -qm pinned
leaf=$(git rev-parse HEAD)
echo latest > message
git commit -qam latest
cd ../lib
git config -f .gitmodules submodule.nested.path 'nested lib'
git config -f .gitmodules submodule.nested.url ../leaf.git
git update-index --add --cacheinfo 160000,"$leaf","nested lib"
git add .gitmodules
git commit -qm library
lib=$(git rev-parse HEAD)
cd ../app
mkdir src
echo "FROM scratch" > src/Dockerfile
git config -f .gitmodules submodule.library.path src/lib
git config -f .gitmodules submodule.library.url ../lib.git
git config -f .gitmodules submodule.outside.path outside
git config -f .gitmodules submodule.outside.url "file://$FIXTURE/leaf"
git update-index --add --cacheinfo 160000,"$lib",src/lib
git update-index --add --cacheinfo 160000,"$leaf",outside
git add .gitmodules src/Dockerfile
git commit -qm project
git tag v1
"#,
        ),
    ]) {
        Ok(dir) => dir,
        Err(error) => return Err(error.into()),
    };
    let setup = match Command::new("sh")
        .arg("setup")
        .current_dir(dir.path())
        .env("FIXTURE", dir.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.org")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.org")
        .output()
    {
        Ok(out) => out,
        Err(error) => return Err(error.into()),
    };
    assert!(
        setup.status.success(),
        "{}",
        String::from_utf8_lossy(&setup.stderr)
    );
    let path = match std::env::var_os("PATH") {
        Some(path) => path,
        None => return Err("Git test requires PATH".into()),
    };
    let mut cmd = match builder(dir.path()) {
        Ok(cmd) => cmd,
        Err(error) => return Err(error.into()),
    };
    cmd.arg("build")
        .env("PATH", path)
        .env("FIXTURE", dir.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_SSH_COMMAND", "sh \"$FIXTURE/ssh\"")
        .env("GIT_SSH_VARIANT", "ssh");
    for (scope, output, nested) in [
        ("src", "app-tree", "lib/nested lib"),
        ("src/lib/nested lib", "leaf-tree", ""),
    ] {
        let out = match cmd.env("SCOPE", scope).output() {
            Ok(out) => out,
            Err(error) => return Err(error.into()),
        };
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let dest = dir.path().join(output);
        match tar::Archive::new(out.stdout.as_slice()).unpack(&dest) {
            Ok(()) => (),
            Err(error) => return Err(error.into()),
        }
        let leaf = dest.join(nested);
        match fs::read_to_string(leaf.join("message")) {
            Ok(message) => assert_eq!(message, "pinned\n"),
            Err(error) => return Err(error.into()),
        }
        for name in [
            dest.join(".git"),
            leaf.join(".git"),
            leaf.join("hidden"),
            dest.join("outside"),
        ] {
            match name.try_exists() {
                Ok(false) => continue,
                Ok(true) => return Err(format!("unexpected file {}", name.display()).into()),
                Err(error) => return Err(error.into()),
            }
        }
    }
    let out = match cmd.env("SCOPE", "").output() {
        Ok(out) => out,
        Err(error) => return Err(error.into()),
    };
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{error}");
    assert!(out.stdout.is_empty());
    assert!(error.contains("cannot fetch submodule outside"), "{error}");
    Ok(())
}
