mod args;
#[cfg(unix)]
mod build;
mod buildargs;
#[cfg(target_os = "linux")]
mod buildkit;
mod check;
mod completions;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod compose;
#[cfg(unix)]
mod container;
mod control;
mod dockerctx;
mod image;
#[cfg(unix)]
mod info;
mod lesson;
#[cfg(unix)]
mod manage;
mod network;
mod preferences;
mod registry;
#[cfg(unix)]
mod run;
#[cfg(unix)]
mod sandbox;
#[cfg(unix)]
mod service;
#[cfg(target_os = "linux")]
mod swarm;
mod table;
mod terraform;
mod tui;
mod volume;

use args::{Cli, Cmd};
use clap::Parser;

fn migrate(
    from: podbag::client::Choice,
    to: podbag::client::Choice,
    kind: &str,
    name: &str,
    destination_defaults: bool,
) -> i32 {
    use podbag::client::{Client, Kind, Target, migration, podbag_program};
    let connect =
        |choice| Target::find(Some(choice), &podbag_program()).map(|t| Client::new(t.endpoint));
    let kind = match kind {
        "container" => Kind::Containers,
        "image" => Kind::Images,
        "volume" => Kind::Volumes,
        _ => return 2,
    };
    let result = (|| {
        migration::migrate_with_destination_name(
            &connect(&from)?,
            &connect(&to)?,
            kind,
            name,
            destination_defaults,
            |phase| eprintln!("{phase}"),
        )
    })();
    match result {
        Ok(name) => {
            println!("Verified {name} on {}", to.label());
            0
        }
        Err(e) => {
            eprintln!("podbag: {e}");
            1
        }
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == podbag::wsl::IDLE_PROBE)
    {
        std::process::exit(i32::from(podbag::wsl::idle_probe().is_err()));
    }
    #[cfg(target_os = "linux")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == podbag::wsl::KEEPALIVE)
    {
        std::process::exit(i32::from(podbag::wsl::keepalive().is_err()));
    }
    #[cfg(target_os = "linux")]
    if let Some(result) = podbag::wsl::drive_mount_command(std::env::args_os()) {
        if let Err(err) = result {
            eprintln!("podbag: cannot mount the WSL drive: {err}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }
    #[cfg(target_os = "linux")]
    let _wsl_activity = {
        let forwarded = std::env::var(podbag::wsl::COMMAND_ENV).as_deref() == Ok("1");
        // SAFETY: still at startup. Helpers must not inherit the forwarded-command lease.
        unsafe { std::env::remove_var(podbag::wsl::COMMAND_ENV) };
        forwarded.then(|| {
            podbag::wsl::protect_work().unwrap_or_else(|e| {
                eprintln!("podbag: cannot protect the WSL command: {e}");
                std::process::exit(125);
            })
        })
    };
    // A login a front end (macOS, Windows) sent with the command: kept in memory, gone
    // from the environment before any thread or child process starts.
    // SAFETY: the first thing in main; no other thread runs yet.
    unsafe { podbag::image::auth::take_front_end_logins() };
    // This is the CLI even when downloaded or renamed to another filename. Both its
    // helpers and its TUI must use this binary; library hosts still discover podbag.
    if std::env::var_os("PODBAG_BIN").is_none_or(|b| b.is_empty())
        && let Ok(exe) = std::env::current_exe()
    {
        // SAFETY: still at startup, before any thread or child process starts.
        unsafe { std::env::set_var("PODBAG_BIN", exe) };
    }
    // PID 1 of the macOS VM: podbag is its initramfs's /init, which the kernel starts as
    // `/init __vm-init`. Anywhere else (a container's entry point, `unshare -pf`), PID 1
    // is a CLI like any other.
    #[cfg(target_os = "linux")]
    if std::process::id() == 1
        && std::env::args_os()
            .nth(1)
            .is_some_and(|a| a == podbag::vm::proto::INIT_ARG)
    {
        podbag::vm::guest::vm_init_main();
    }
    #[cfg(unix)]
    if let Some(root) = std::env::var_os(podbag::volume_lesson::SCOPE) {
        let root = std::path::Path::new(&root);
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if args.len() >= 2 && args[0] == "lab" && args[1] == "docker-step" {
            std::process::exit(lesson::docker_step(root, args[2..].to_vec()));
        }
        std::process::exit(lesson::scoped(root, Cli::parse().cmd));
    }
    #[cfg(target_os = "macos")]
    if let Some(code) = macos_front() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = windows_front(std::env::args().skip(1).collect()) {
        std::process::exit(code);
    }
    let cli = Cli::try_parse().unwrap_or_else(|e| {
        if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("network"))
            && let Ok(args) = std::env::args_os()
                .skip(1)
                .map(|a| a.into_string())
                .collect::<Result<Vec<_>, _>>()
            && let Some(cli) = extended_network(&args, &e)
        {
            return cli;
        }
        e.exit()
    });
    #[cfg(target_os = "linux")]
    let activity = _wsl_activity
        .is_none()
        .then(|| service::cli_activity(&cli.cmd))
        .flatten();
    let code = dispatch(cli.cmd);
    #[cfg(target_os = "linux")]
    if let Some(activity) = activity {
        let _ = activity.set_modified(std::time::SystemTime::now());
    }
    std::process::exit(code);
}

/// On Windows, commands run in podbag's WSL2 distribution; only `vm …`, help and the
/// version stay here.
#[cfg(windows)]
fn windows_front(args: Vec<String>) -> Option<i32> {
    match args.first().map(String::as_str) {
        Some(podbag::windows::IDLE_MONITOR) => {
            Some(i32::from(podbag::windows::idle_monitor().is_err()))
        }
        Some("tui") => {
            // A host TUI can run Windows tools. Unix sockets are reached inside WSL.
            let cli = match parse(&args) {
                Ok(cli) => cli,
                Err(e) => e.exit(),
            };
            if let Cmd::Tui { engine, .. } = cli.cmd {
                let requested = engine.or_else(podbag::client::choice::saved).or_else(|| {
                    std::env::var("DOCKER_HOST")
                        .ok()
                        .filter(|v| v.starts_with("unix://"))
                        .and_then(|v| podbag::client::Choice::parse(&v))
                });
                if let Some(choice @ podbag::client::Choice::Socket(_)) = requested {
                    let mut args = args;
                    if !args
                        .iter()
                        .any(|a| a == "--engine" || a.starts_with("--engine="))
                    {
                        args.extend(["--engine".into(), choice.to_setting()]);
                    }
                    return Some(podbag::windows::forward(&args, &[]));
                }
            }
            None
        }
        // podbag.exe itself is replaced; the next command updates the engine in WSL.
        None | Some("-h" | "--help" | "help" | "-V" | "--version" | "upgrade") => None,
        // Windows' docker CLI and its contexts.
        Some("system") if args.get(1).is_some_and(|a| a == "docker") => None,
        // Checked here first: help and wrong arguments need no WSL.
        Some(_) => match parse(&args) {
            Err(e) => e.exit(),
            // Logins stay on Windows: in its config and credential manager.
            Ok(cli) if matches!(&cli.cmd, Cmd::Build(a) if a.buildkit) => {
                eprintln!("podbag: managed BuildKit is available on native Linux only");
                Some(125)
            }
            Ok(cli) if runs_here(&cli) => None,
            Ok(cli)
                if matches!(
                    cli.cmd,
                    Cmd::System {
                        cmd: args::SystemCmd::DialStdio { observe: true, .. }
                    }
                ) =>
            {
                Some(podbag::windows::forward_observer())
            }
            Ok(cli) => Some(match wsl_argv(&cli, args) {
                Ok(argv) => podbag::windows::forward(&argv, &forwarded_logins(&cli)),
                Err(e) => {
                    eprintln!("podbag: {e}");
                    125
                }
            }),
        },
    }
}

/// The arguments with the Windows paths they name (`-v`, `--rootfs`, `load -i`,
/// `save -o`) as WSL sees them. Only as many values as clap read are changed, the first
/// ones in the arguments: those come before the image and the command it runs.
#[cfg(any(windows, test))]
fn wsl_argv(cli: &Cli, mut argv: Vec<String>) -> Result<Vec<String>, String> {
    use podbag::wsl::{wsl_path, wsl_volume};
    for (i, prefix) in swarm_input_files(cli, &argv) {
        let (option, path) = argv[i].split_at(prefix);
        if matches!(cli.cmd, Cmd::Stack(_)) {
            let paths = compose_paths(path)?;
            let paths = paths
                .iter()
                .map(|p| wsl_path(p))
                .collect::<Result<Vec<_>, _>>()?;
            let mut record = csv::Writer::from_writer(Vec::new());
            record.write_record(paths).map_err(|e| e.to_string())?;
            let bytes = record.into_inner().map_err(|e| e.to_string())?;
            let value = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            argv[i] = format!("{option}{}", value.strip_suffix('\n').unwrap_or(&value));
        } else if path != "-" {
            argv[i] = format!("{option}{}", wsl_path(path)?);
        }
    }
    match &cli.cmd {
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Create(a),
        } => {
            rewrite(
                &mut argv,
                None,
                "--workspace",
                usize::from(a.workspace.is_some()),
                wsl_path,
            )?;
            rewrite(
                &mut argv,
                None,
                "--repo",
                usize::from(a.repo.is_some()),
                wsl_path,
            )?;
        }
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Branches { .. },
        } => rewrite(&mut argv, None, "--repo", 1, wsl_path)?,
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Mcp(a),
        } if a.repo.is_some() => {
            rewrite(&mut argv, None, "--repo", 1, wsl_path)?;
        }
        Cmd::Run(a) | Cmd::Create(a) => {
            rewrite(&mut argv, Some('v'), "--volume", a.volume.len(), wsl_volume)?;
            let rootfs = usize::from(a.rootfs.is_some());
            rewrite(&mut argv, None, "--rootfs", rootfs, wsl_path)?;
        }
        Cmd::Swarm {
            cmd: args::SwarmCmd::Ca(_),
        } => {
            rewrite(&mut argv, None, "--ca-cert", usize::MAX, wsl_path)?;
            rewrite(&mut argv, None, "--ca-key", usize::MAX, wsl_path)?;
        }
        Cmd::Swarm {
            cmd:
                args::SwarmCmd::WorkerAdd {
                    ssh_config: Some(_),
                    ..
                },
        } => {
            rewrite(&mut argv, None, "--ssh-config", 1, wsl_path)?;
        }
        Cmd::Load { input: Some(_), .. } => rewrite(&mut argv, Some('i'), "--input", 1, wsl_path)?,
        Cmd::Image {
            cmd:
                args::ImageCmd::Import {
                    change,
                    message,
                    source,
                    image,
                },
        } => {
            argv = vec!["image".to_string(), "import".to_string()];
            for instruction in change {
                argv.push(format!("--change={instruction}"));
            }
            if let Some(message) = message {
                argv.push(format!("--message={message}"));
            }
            argv.push("--".to_string());
            argv.push(if source == "-" || podbag::image::archive_url(source) {
                source.clone()
            } else {
                wsl_path(source)?
            });
            argv.extend(image.iter().cloned());
        }
        Cmd::Save {
            output: Some(_), ..
        }
        | Cmd::Export {
            output: Some(_), ..
        } => rewrite(&mut argv, Some('o'), "--output", 1, wsl_path)?,
        Cmd::Build(a) => {
            rewrite(
                &mut argv,
                Some('f'),
                "--file",
                usize::from(a.file.is_some()),
                wsl_path,
            )?;
            // The context is the one positional argument: the last word that is it.
            if a.context != "-"
                && let Some(i) = argv.iter().rposition(|w| *w == a.context)
            {
                argv[i] = wsl_path(&a.context)?;
            }
        }
        _ => {}
    }
    Ok(argv)
}

/// Docker's compose-file flag accepts a CSV record, including quoted commas.
#[cfg(any(target_os = "macos", windows, test))]
fn compose_paths(value: &str) -> Result<Vec<String>, String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(value.as_bytes());
    let record = reader
        .records()
        .next()
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    Ok(record.iter().map(str::to_owned).collect())
}

/// Host files consumed by Swarm object creation and stack loading. Return the
/// index and the length of any attached option prefix, such as `-cFILE`.
#[cfg(any(target_os = "macos", windows, test))]
fn swarm_input_files(cli: &Cli, argv: &[String]) -> Vec<(usize, usize)> {
    let mut files = Vec::new();
    let mut args = argv.iter().enumerate().skip(2);
    match (&cli.cmd, argv.get(1).map(String::as_str)) {
        (Cmd::Stack(_), Some("deploy" | "up" | "config")) => {
            while let Some((i, arg)) = args.next() {
                if matches!(arg.as_str(), "-c" | "--compose-file") {
                    if let Some((j, _)) = args.next() {
                        files.push((j, 0))
                    }
                } else if arg.starts_with("--compose-file=") {
                    files.push((i, "--compose-file=".len()))
                } else if arg.starts_with("-c") && arg.len() > 2 {
                    files.push((i, if arg.starts_with("-c=") { 3 } else { 2 }))
                }
            }
        }
        (Cmd::Config(_) | Cmd::Secret(_), Some("create")) => {
            let mut positional = 0;
            let mut end = false;
            while let Some((i, arg)) = args.next() {
                if !end && arg == "--" {
                    end = true;
                    continue;
                }
                if !end
                    && matches!(
                        arg.as_str(),
                        "-l" | "--label" | "-d" | "--driver" | "--template-driver"
                    )
                {
                    args.next();
                    continue;
                }
                if !end && arg.starts_with('-') && arg != "-" {
                    continue;
                }
                positional += 1;
                if positional == 2 {
                    files.push((i, 0));
                    break;
                }
            }
        }
        _ => {}
    }
    files
}

/// Change the values of the first `count` uses of an option: `--long=VALUE`,
/// `--long VALUE`, `-s VALUE`, or flags without values ending in it (`-itv VALUE`).
#[cfg(any(windows, test))]
fn rewrite(
    argv: &mut [String],
    short: Option<char>,
    long: &str,
    mut count: usize,
    change: fn(&str) -> Result<String, String>,
) -> Result<(), String> {
    let takes_next = |a: &str| {
        a == long
            || short.is_some_and(|s| {
                a.strip_prefix('-').is_some_and(|f| {
                    !f.starts_with('-')
                        && f.ends_with(s)
                        && f[..f.len() - 1].chars().all(|c| "ditq".contains(c))
                })
            })
    };
    let mut i = 1;
    while count > 0 && i < argv.len() {
        let a = argv[i].clone();
        if a == "--" {
            break;
        }
        if let Some(v) = a.strip_prefix(long).and_then(|r| r.strip_prefix('=')) {
            argv[i] = format!("{long}={}", change(v)?);
            count -= 1;
        } else if takes_next(&a) && i + 1 < argv.len() {
            argv[i + 1] = change(&argv[i + 1])?;
            count -= 1;
            i += 1;
        }
        i += 1;
    }
    Ok(())
}

/// Decide whether to run a command on the Mac or forward it to Podbag's Linux VM.
#[cfg(target_os = "macos")]
fn macos_front() -> Option<i32> {
    // Compose runs on the Mac and can take paths that are not UTF-8.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "compose")
    {
        return None;
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("__vm-host") => Some(podbag::macos::host::host_main()),
        Some("__vm-standby") => Some(podbag::macos::standby::standby_main()),
        // The Mac's program is replaced; the VM runs the guest it carries.
        None | Some("-h" | "--help" | "help" | "-V" | "--version" | "upgrade") => None,
        // Clients of the Docker API: they use the Mac's docker.sock, which starts the VM.
        Some("tui") => None,
        Some("system") if args.get(1).is_some_and(|a| a == "dial-stdio") => None,
        // The Mac's docker CLI and its contexts.
        Some("system") if args.get(1).is_some_and(|a| a == "docker") => None,
        // Helpers the library starts on this Mac (`__store`, `__shim`, …) run here.
        Some(helper) if helper.starts_with("__") => None,
        // Checked here first: help and wrong arguments need no VM.
        Some(_) => match parse(&args) {
            Err(e) => e.exit(),
            // Logins stay on this Mac: in its config and keychain.
            Ok(cli) if matches!(&cli.cmd, Cmd::Build(a) if a.buildkit) => {
                eprintln!("podbag: managed BuildKit is available on native Linux only");
                Some(125)
            }
            Ok(cli) if runs_here(&cli) => None,
            Ok(cli) => Some(podbag::macos::cli::forward(mac_command(&cli, args))),
        },
    }
}

/// Commands a front end (macOS, Windows) runs itself: they use the logins kept on this
/// side, and need no containers.
#[cfg(any(target_os = "macos", windows))]
fn runs_here(cli: &Cli) -> bool {
    matches!(
        cli.cmd,
        Cmd::Completions { .. }
            | Cmd::Lab { .. }
            | Cmd::Login { .. }
            | Cmd::Logout { .. }
            | Cmd::Search { .. }
            | Cmd::Migrate { .. }
            | Cmd::Terraform { .. }
            | Cmd::Dashboard(_)
            | Cmd::Vm { .. }
    )
}

/// The Docker create parser stops reading flags at the image. Ignore all container arguments after it.
#[cfg(any(target_os = "macos", windows, test))]
fn service_registry_image(args: &[String]) -> Option<&str> {
    let (command, flags) = args.split_first()?;
    if command != "create" {
        return None;
    }
    let mut args = flags.iter().map(String::as_str);
    let mut auth = false;
    while let Some(arg) = args.next() {
        if arg == "--" {
            return args.next().filter(|_| auth);
        }
        if !arg.starts_with('-') {
            return auth.then_some(arg);
        }
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg, None), |(f, v)| (f, Some(v)));
        if flag == "--with-registry-auth" {
            auth = value.is_none_or(|v| matches!(v, "1" | "t" | "T" | "true" | "TRUE" | "True"));
        } else if flag.starts_with("--") {
            if value.is_none()
                && !matches!(
                    flag,
                    "--detach"
                        | "--quiet"
                        | "--tty"
                        | "--read-only"
                        | "--init"
                        | "--no-resolve-image"
                        | "--no-healthcheck"
                        | "--help"
                )
            {
                args.next()?;
            }
        } else {
            // Short boolean flags can be grouped before a flag taking a value.
            let rest = flag
                .trim_start_matches('-')
                .trim_start_matches(['d', 'q', 't']);
            if rest.len() == 1 && value.is_none() {
                args.next()?;
            }
        }
    }
    None
}

/// The logins a forwarded command needs, as environment for the engine in the VM or WSL:
/// Docker's config and its credential helpers (the keychain on a Mac) are on this side.
/// `build` takes one for each registry its Dockerfile pulls from. `run` and `create` skip
/// Docker Hub's official images, which need none: a credential helper would slow every
/// start.
#[cfg(any(target_os = "macos", windows))]
fn forwarded_logins(cli: &Cli) -> Vec<(String, String)> {
    use podbag::image::{auth, reference::Reference};
    let images = match &cli.cmd {
        Cmd::Pull { image } | Cmd::Push { image } => vec![image.clone()],
        Cmd::Service(opts) => match opts.basic_service() {
            Some(args::ServiceCmd::Create { image, .. }) => vec![image],
            _ => service_registry_image(&opts.args)
                .into_iter()
                .map(str::to_owned)
                .collect(),
        },
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Create(a),
        } => vec![a.image.clone()],
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Mcp(a),
        } => a.image.iter().cloned().collect(),
        Cmd::Run(a) | Cmd::Create(a) if a.rootfs.is_none() => {
            a.args.first().cloned().into_iter().collect()
        }
        Cmd::Build(a) => buildargs::pulled_images(a),
        _ => Vec::new(),
    };
    let mut logins: Vec<(String, auth::AuthConfig)> = Vec::new();
    for r in images.iter().filter_map(|i| Reference::parse(i).ok()) {
        let official = r.registry == "docker.io" && r.repository.starts_with("library/");
        if official && matches!(cli.cmd, Cmd::Run(_) | Cmd::Create(_)) {
            continue;
        }
        if logins.iter().any(|(registry, _)| *registry == r.registry) {
            continue;
        }
        if let Some(login) = auth::lookup(&r.registry) {
            logins.push((r.registry, login));
        }
    }
    if logins.is_empty() {
        return Vec::new();
    }
    vec![(auth::AUTH_ENV.to_string(), auth::encode_map(&logins))]
}

#[cfg(any(target_os = "macos", windows, test))]
fn parse(args: &[String]) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(std::iter::once("podbag".to_string()).chain(args.iter().cloned()))
        .or_else(|e| extended_network(args, &e).ok_or(e))
}

fn extended_network(args: &[String], error: &clap::Error) -> Option<Cli> {
    if args.first().is_some_and(|s| s == "network")
        && matches!(
            error.kind(),
            clap::error::ErrorKind::UnknownArgument | clap::error::ErrorKind::InvalidSubcommand
        )
    {
        return Some(Cli {
            cmd: Cmd::ExtendedNetwork(args::SwarmOptions {
                args: args[1..].to_vec(),
            }),
        });
    }
    None
}

/// What the Mac's side must know of a command it sends to the VM: whether it reads stdin,
/// the Mac paths it names, and the Mac's values of `-e NAME`.
#[cfg(target_os = "macos")]
fn mac_command(cli: &Cli, argv: Vec<String>) -> podbag::macos::cli::Forward {
    let mut f = podbag::macos::cli::Forward {
        argv,
        stdin: false,
        paths: Vec::new(),
        env: forwarded_logins(cli),
    };
    for (i, prefix) in swarm_input_files(cli, &f.argv) {
        let path = &f.argv[i][prefix..];
        let paths = if matches!(cli.cmd, Cmd::Stack(_)) {
            compose_paths(path).unwrap_or_else(|_| vec![path.to_owned()])
        } else {
            vec![path.to_owned()]
        };
        for path in paths {
            if path == "-" {
                f.stdin = true;
            } else {
                f.paths.push(path);
            }
        }
    }
    match &cli.cmd {
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Create(a),
        } => {
            f.paths.extend(a.workspace.clone());
            f.paths.extend(a.repo.clone());
        }
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Branches { repo, .. },
        } => f.paths.push(repo.clone()),
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Mcp(a),
        } => {
            f.stdin = !a.check;
            f.paths.extend(a.repo.clone());
        }
        Cmd::Sandbox {
            cmd: args::SandboxCmd::Exec { interactive, .. },
        } => f.stdin = *interactive,
        Cmd::Run(a) | Cmd::Create(a) => {
            f.stdin = matches!(cli.cmd, Cmd::Run(_)) && a.interactive && !a.detach;
            for v in &a.volume {
                if let Ok(podbag::MountRequest::Bind { source, .. }) =
                    podbag::volume::parse_volume_arg(v)
                {
                    f.paths.push(source);
                }
            }
            f.paths.extend(a.rootfs.clone());
            f.argv = fill_env(&f.argv, a.args.len());
        }
        Cmd::Exec(a) => {
            f.stdin = a.interactive;
            f.argv = fill_env(&f.argv, a.args.len());
        }
        Cmd::Swarm {
            cmd: args::SwarmCmd::Unlock(_),
        } => f.stdin = true,
        Cmd::Swarm {
            cmd: args::SwarmCmd::Ca(opts),
        } => {
            let mut args = opts.args.iter();
            while let Some(arg) = args.next() {
                if matches!(arg.as_str(), "--ca-cert" | "--ca-key") {
                    f.paths.extend(args.next().cloned());
                } else if let Some(path) = arg
                    .strip_prefix("--ca-cert=")
                    .or_else(|| arg.strip_prefix("--ca-key="))
                {
                    f.paths.push(path.to_owned());
                }
            }
        }
        Cmd::Swarm {
            cmd:
                args::SwarmCmd::WorkerAdd {
                    ssh_config: Some(path),
                    ..
                },
        } => f.paths.push(path.display().to_string()),
        Cmd::Start {
            attach,
            interactive,
            ..
        } => f.stdin = *attach && *interactive,
        Cmd::Load { input, .. } => match input {
            Some(p) => f.paths.push(p.display().to_string()),
            None => f.stdin = true,
        },
        Cmd::Image {
            cmd: args::ImageCmd::Import { source, .. },
        } => {
            f.stdin = source == "-";
            if !f.stdin && !podbag::image::archive_url(source) {
                f.paths.push(source.clone());
            }
        }
        Cmd::Save {
            output: Some(p), ..
        }
        | Cmd::Export {
            output: Some(p), ..
        } => f.paths.push(p.display().to_string()),
        Cmd::Build(a) => {
            if a.context == "-" {
                f.stdin = true;
            } else {
                f.paths.push(a.context.clone());
                f.paths.extend(a.file.clone());
            }
        }
        Cmd::System {
            cmd: args::SystemCmd::RegistryProxy { set },
        } => f.stdin = *set,
        Cmd::System {
            cmd: args::SystemCmd::Service {
                socket: Some(p), ..
            },
        } => f.paths.push(p.display().to_string()),
        Cmd::System {
            cmd:
                args::SystemCmd::Config {
                    cmd: args::ConfigCmd::Check | args::ConfigCmd::Apply,
                },
        } => f.stdin = true,
        _ => {}
    }
    f
}

/// `-e NAME` (no value) takes NAME's value from the Mac, as a local `run` takes it from
/// its own environment: the VM's is not the Mac's. Only the options before the
/// `trailing` arguments (image and command) are rewritten, and only when clap then reads
/// the same options with the values filled in.
#[cfg(target_os = "macos")]
fn fill_env(argv: &[String], trailing: usize) -> Vec<String> {
    let value = |name: &str| -> Option<String> {
        (!name.contains('=') && !name.is_empty())
            .then(|| std::env::var(name).ok().map(|v| format!("{name}={v}")))
            .flatten()
    };
    // `-e`, `--env`, or boolean short flags ending in e (`-ite`): the value comes next.
    let takes_next = |a: &str| {
        a == "--env"
            || a.strip_prefix('-').is_some_and(|f| {
                !f.starts_with('-')
                    && f.ends_with('e')
                    && f[..f.len() - 1].chars().all(|c| "dit".contains(c))
            })
    };
    let end = argv.len().saturating_sub(trailing);
    let mut out = argv.to_vec();
    let mut i = 0;
    while i < end {
        if takes_next(&argv[i]) && i + 1 < end {
            if let Some(v) = value(&argv[i + 1]) {
                out[i + 1] = v;
            }
            i += 2;
            continue;
        }
        if let Some(v) = argv[i].strip_prefix("--env=").and_then(value) {
            out[i] = format!("--env={v}");
        }
        i += 1;
    }
    let env_of = |cli: &Cli| match &cli.cmd {
        Cmd::Run(a) | Cmd::Create(a) => Some(a.env.clone()),
        Cmd::Exec(a) => Some(a.env.clone()),
        _ => None,
    };
    let expected = parse(argv)
        .ok()
        .and_then(|c| env_of(&c))
        .map(|env| env.iter().map(|e| value(e).unwrap_or(e.clone())).collect());
    match parse(&out) {
        Ok(c) if env_of(&c).is_some() && env_of(&c) == expected => out,
        _ => argv.to_vec(),
    }
}

#[cfg(unix)]
fn dispatch(cmd: Cmd) -> i32 {
    match cmd {
        Cmd::Terraform {
            action,
            project,
            aws_version,
        } => terraform::command(action, &project, &aws_version),
        Cmd::Completions { shell } => completions::print(shell),
        Cmd::Info { json } => info::run(json),
        Cmd::Lab { cmd } => lesson::command(cmd),
        Cmd::Sandbox { cmd } => sandbox::command(cmd),
        Cmd::Run(a) => run::run(a),
        Cmd::Create(a) => run::create(a),
        Cmd::Start {
            attach,
            interactive,
            containers,
        } => container::start(&containers, attach, interactive),
        Cmd::Restart { time, containers } => container::restart(&containers, time),
        Cmd::Dashboard(cmd) => control::run(cmd),
        #[cfg(target_os = "macos")]
        Cmd::Vm { args } => podbag::macos::cli::vm_command(&args),
        Cmd::Migrate {
            from,
            to,
            kind,
            name,
            destination_defaults,
        } => migrate(from, to, &kind, &name, destination_defaults),
        Cmd::Pull { image } => image::pull(&image),
        Cmd::Push { image } => registry::push(&image),
        Cmd::Tag { source, target } => registry::tag(&source, &target),
        Cmd::Login {
            server,
            username,
            password,
            password_stdin,
        } => registry::login(server.as_deref(), username, password, password_stdin),
        Cmd::Logout { server } => registry::logout(server.as_deref()),
        Cmd::Search {
            term,
            limit,
            no_trunc,
        } => registry::search(&term, limit, no_trunc),
        Cmd::Images => image::images(),
        Cmd::CheckImage { image } => image::check_image(&image),
        Cmd::Check { apparmor_profile } => check::run(apparmor_profile),
        Cmd::Rmi { images } => image::rmi(&images),
        Cmd::Load { input, quiet } => image::load(input.as_deref(), quiet),
        Cmd::Image {
            cmd:
                args::ImageCmd::Import {
                    change,
                    message,
                    source,
                    image,
                },
        } => image::import(
            &source,
            podbag::image::ImportOptions {
                name: image,
                message: message.unwrap_or_default(),
                changes: change,
            },
        ),
        Cmd::Image {
            cmd: args::ImageCmd::History { image, no_trunc },
        } => image::history(&image, no_trunc),
        Cmd::Save { output, images } => image::save(output.as_deref(), &images),
        Cmd::Build(a) => build::build(a),
        Cmd::Commit {
            change,
            container: c,
            image,
            author,
            message,
        } => build::commit(
            &c,
            image,
            change,
            author.as_deref().unwrap_or_default(),
            message.as_deref().unwrap_or_default(),
        ),
        Cmd::Export {
            output,
            container: c,
        } => build::export(&c, output.as_deref()),
        Cmd::Diff { container: c } => build::diff(&c),
        Cmd::System {
            cmd:
                args::SystemCmd::Service {
                    socket,
                    timeout,
                    print_units,
                    buildkit,
                },
        } => service::service(socket, timeout, print_units, buildkit),
        Cmd::System {
            cmd: args::SystemCmd::DialStdio { socket, observe },
        } => service::dial_stdio(socket, observe),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        Cmd::Compose { args } => compose::run(args),
        Cmd::Tui {
            once,
            engine,
            no_mouse,
            settings,
        } => tui::run(once, engine, !no_mouse, settings),
        Cmd::System { cmd } => image::system(cmd),
        Cmd::Cri { cmd } => cri(cmd),
        #[cfg(target_os = "linux")]
        Cmd::Swarm { cmd } => swarm::manage(cmd).map_or_else(|e| image::report(&e), |()| 0),
        #[cfg(target_os = "linux")]
        Cmd::Service(opts) => {
            swarm::group("service", opts).map_or_else(|e| image::report(&e), |()| 0)
        }
        #[cfg(target_os = "linux")]
        Cmd::Node(opts) => swarm::group("node", opts).map_or_else(|e| image::report(&e), |()| 0),
        #[cfg(target_os = "linux")]
        Cmd::Stack(opts) => swarm::group("stack", opts).map_or_else(|e| image::report(&e), |()| 0),
        #[cfg(target_os = "linux")]
        Cmd::Secret(opts) => {
            swarm::group("secret", opts).map_or_else(|e| image::report(&e), |()| 0)
        }
        #[cfg(target_os = "linux")]
        Cmd::Config(opts) => {
            swarm::group("config", opts).map_or_else(|e| image::report(&e), |()| 0)
        }
        #[cfg(not(target_os = "linux"))]
        Cmd::Swarm { .. }
        | Cmd::Service(_)
        | Cmd::Node(_)
        | Cmd::Stack(_)
        | Cmd::Secret(_)
        | Cmd::Config(_) => unsupported(),
        Cmd::Ps { all, quiet } => container::ps(all, quiet),
        Cmd::Inspect { container: c } => container::inspect(&c),
        Cmd::Logs {
            follow,
            tail,
            container: c,
        } => container::logs(&c, follow, tail),
        Cmd::Rm {
            force,
            volumes,
            containers,
        } => container::rm(&containers, force, volumes),
        Cmd::Volume { cmd } => volume::run(cmd),
        #[cfg(target_os = "linux")]
        Cmd::ExtendedNetwork(opts) => {
            swarm::group("network", opts).map_or_else(|e| image::report(&e), |()| 0)
        }
        #[cfg(not(target_os = "linux"))]
        Cmd::ExtendedNetwork(_) => unsupported(),
        Cmd::Network { cmd } => network::run(cmd),
        Cmd::Stop { time, containers } => container::stop(&containers, time),
        Cmd::Kill { signal, containers } => container::kill(&containers, &signal),
        Cmd::Exec(a) => container::exec(a),
        Cmd::Stats {
            no_stream,
            all,
            containers,
        } => manage::stats(&containers, all, no_stream),
        Cmd::Top { container, ps_args } => manage::top(&container, &ps_args),
        Cmd::Pause { containers } => manage::pause(&containers),
        Cmd::Unpause { containers } => manage::unpause(&containers),
        Cmd::Rename {
            container,
            new_name,
        } => manage::rename(&container, &new_name),
        Cmd::Update(a) => manage::update(&a),
        Cmd::ExecHelper { id, request } => exec_helper(&id, &request),
        Cmd::ArchiveHelper { id, request } => archive_helper(&id, &request),
        Cmd::CheckpointHelper { id, request } => checkpoint_helper(&id, &request),
        #[cfg(target_os = "linux")]
        Cmd::VmAgent => podbag::vm::agent::vm_agent_main(),
        #[cfg(not(target_os = "linux"))]
        Cmd::VmAgent => unsupported(),
        #[cfg(target_os = "linux")]
        Cmd::Keeper { runtime } => podbag::keeper::keeper_main(&runtime),
        #[cfg(not(target_os = "linux"))]
        Cmd::Keeper { .. } => {
            eprintln!("podbag: the keeper runs on Linux only");
            1
        }
        Cmd::Shim {
            id,
            mode,
            keep_on_failure,
        } => {
            let mode = match mode.as_deref() {
                Some("attached") => Some(podbag::helper::ShimMode::Attached),
                Some("detached") => Some(podbag::helper::ShimMode::Detached),
                _ => None,
            };
            podbag::shim::shim_main(&id, mode, keep_on_failure)
        }
        Cmd::Store { op } => podbag::store::ops::helper_main(&op),
        Cmd::Session => session_helper(),
        #[cfg(target_os = "linux")]
        Cmd::NetworkAttachment {
            id,
            network,
            change,
        } => podbag::network::attachment_main(&id, &network, &change),
        #[cfg(not(target_os = "linux"))]
        Cmd::NetworkAttachment { .. } => unsupported(),
        #[cfg(target_os = "linux")]
        Cmd::PodInit { userns } => podbag::cri::pod::pause_main(userns.as_deref()),
        #[cfg(not(target_os = "linux"))]
        Cmd::PodInit { .. } => unsupported(),
        #[cfg(target_os = "linux")]
        Cmd::PodNamespaces { request } => podbag::cri::pod::podns_main(&request),
        #[cfg(not(target_os = "linux"))]
        Cmd::PodNamespaces { .. } => unsupported(),
        Cmd::Restarter { id } => podbag::restart::restart_main(&id),
        Cmd::Probe { id, start_period } => podbag::health::probe_main(&id, start_period),
        Cmd::InstallSelf { dest } => install_self(&dest),
        Cmd::Upgrade {
            check,
            version,
            yes,
            json,
        } => upgrade(check, version, yes, json),
    }
}

fn upgrade(check: bool, version: Option<String>, yes: bool, json: bool) -> i32 {
    podbag::upgrade::upgrade_main(podbag::upgrade::Options {
        check,
        version,
        yes,
        json,
    })
}

#[cfg(unix)]
fn install_self(dest: &std::path::Path) -> i32 {
    match podbag::wsl::install_self(dest, &mut std::io::stdin().lock()) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("podbag: cannot install {}: {e}", dest.display());
            1
        }
    }
}

/// Image commands work everywhere; containers need Linux (on Windows: WSL2, later).
#[cfg(not(unix))]
fn dispatch(cmd: Cmd) -> i32 {
    match cmd {
        Cmd::Terraform {
            action,
            project,
            aws_version,
        } => terraform::command(action, &project, &aws_version),
        Cmd::Completions { shell } => completions::print(shell),
        Cmd::Lab { cmd } => lesson::command(cmd),
        Cmd::Tui {
            once,
            engine,
            no_mouse,
            settings,
        } => tui::run(once, engine, !no_mouse, settings),
        Cmd::Dashboard(cmd) => control::run(cmd),
        #[cfg(windows)]
        Cmd::Vm { args } => podbag::windows::vm_command(&args),
        Cmd::Migrate {
            from,
            to,
            kind,
            name,
            destination_defaults,
        } => migrate(from, to, &kind, &name, destination_defaults),
        Cmd::Pull { image } => image::pull(&image),
        Cmd::Push { image } => registry::push(&image),
        Cmd::Tag { source, target } => registry::tag(&source, &target),
        Cmd::Login {
            server,
            username,
            password,
            password_stdin,
        } => registry::login(server.as_deref(), username, password, password_stdin),
        Cmd::Logout { server } => registry::logout(server.as_deref()),
        Cmd::Search {
            term,
            limit,
            no_trunc,
        } => registry::search(&term, limit, no_trunc),
        Cmd::Images => image::images(),
        Cmd::CheckImage { image } => image::check_image(&image),
        Cmd::Check { apparmor_profile } => check::run(apparmor_profile),
        Cmd::Rmi { images } => image::rmi(&images),
        Cmd::Load { input, quiet } => image::load(input.as_deref(), quiet),
        Cmd::Save { output, images } => image::save(output.as_deref(), &images),
        Cmd::System { cmd } => image::system(cmd),
        Cmd::Cri { cmd } => cri(cmd),
        Cmd::Volume { cmd } => volume::run(cmd),
        Cmd::Network { cmd } => network::run(cmd),
        Cmd::Upgrade {
            check,
            version,
            yes,
            json,
        } => upgrade(check, version, yes, json),
        _ => unsupported(),
    }
}

#[cfg(not(target_os = "linux"))]
fn unsupported() -> i32 {
    image::report(&podbag::Error::new(
        podbag::ErrorKind::Unsupported,
        "cannot run containers on this operating system",
        "podbag runs containers only on Linux",
        "run podbag on Linux",
    ))
}

#[cfg(target_os = "linux")]
fn exec_helper(id: &str, request: &str) -> i32 {
    podbag::linux::exec::exec_main(id, request)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn exec_helper(_id: &str, _request: &str) -> i32 {
    unsupported()
}

#[cfg(target_os = "linux")]
fn archive_helper(id: &str, request: &str) -> i32 {
    podbag::linux::archive::archive_main(id, request)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn archive_helper(_id: &str, _request: &str) -> i32 {
    unsupported()
}

#[cfg(target_os = "linux")]
fn checkpoint_helper(id: &str, request: &str) -> i32 {
    podbag::checkpoint::dump::dump_main(id, request)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn checkpoint_helper(_id: &str, _request: &str) -> i32 {
    unsupported()
}

#[cfg(target_os = "linux")]
fn session_helper() -> i32 {
    podbag::linux::session::session_main()
}

#[cfg(all(unix, not(target_os = "linux")))]
fn session_helper() -> i32 {
    unsupported()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn via_wsl(args: &[&str]) -> Result<Vec<String>, String> {
        let argv: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let cli = parse(&argv).expect("valid arguments");
        wsl_argv(&cli, argv)
    }

    #[test]
    fn lab_start_takes_tui() {
        use crate::args::LabCmd;
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let tui = |a: &[&str]| match parse(&argv(a)).unwrap().cmd {
            Cmd::Lab {
                cmd: LabCmd::Start { tui, .. },
            } => tui,
            _ => panic!("not lab start"),
        };
        assert!(tui(&["lab", "start", "web-basics", "--tui"]));
        assert!(!tui(&["lab", "start", "web-basics"]));
    }

    #[test]
    fn tui_takes_an_engine_and_no_mouse() {
        use podbag::client::Choice;
        let tui = |args: &[&str]| {
            let argv: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            parse(&argv).map(|cli| match cli.cmd {
                Cmd::Tui {
                    engine, no_mouse, ..
                } => (engine, no_mouse),
                _ => panic!("not tui"),
            })
        };
        assert_eq!(tui(&["tui"]).unwrap(), (None, false));
        assert_eq!(
            tui(&["tui", "--engine", "docker", "--no-mouse"]).unwrap(),
            (Some(Choice::Docker), true)
        );
        assert_eq!(
            tui(&["tui", "--engine=podbag"]).unwrap(),
            (Some(Choice::Podbag), false)
        );
        assert_eq!(
            tui(&["tui", "--engine", "unix:///run/x.sock"]).unwrap().0,
            Some(Choice::Socket("/run/x.sock".into()))
        );
        let e = tui(&["tui", "--engine", "tcp://1.2.3.4:2375"])
            .err()
            .unwrap();
        assert!(e.to_string().contains("podbag, docker"), "{e}");
    }

    #[test]
    fn sandbox_mcp_routes_only_the_configured_scope() {
        assert!(parse(&["sandbox".into(), "mcp".into()]).is_err());
        let both = ["sandbox", "mcp", "--sandbox", "one", "--repo", "."].map(str::to_owned);
        assert!(parse(&both).is_err());
        assert_eq!(
            via_wsl(&["sandbox", "mcp", r"--repo=C:\Projects\demo"]).unwrap()[2],
            "--repo=/mnt/c/Projects/demo"
        );
        let fixed = ["sandbox", "mcp", "--sandbox", "one"];
        assert_eq!(via_wsl(&fixed).unwrap(), fixed);
        #[cfg(target_os = "macos")]
        {
            let args = ["sandbox", "mcp", "--repo", "/projects/demo"]
                .map(str::to_owned)
                .to_vec();
            let forward = mac_command(&parse(&args).unwrap(), args);
            assert!(forward.stdin);
            assert_eq!(forward.paths, ["/projects/demo"]);
            let args = ["sandbox", "mcp", "--check", "--repo", "/projects/demo"]
                .map(str::to_owned)
                .to_vec();
            let forward = mac_command(&parse(&args).unwrap(), args);
            assert!(!forward.stdin);
            assert_eq!(forward.paths, ["/projects/demo"]);
        }
    }

    #[test]
    fn windows_paths_in_volumes_become_wsl_paths_but_not_in_the_command() {
        let out = via_wsl(&[
            "run",
            "--rm",
            "-v",
            r"C:\Users\me\app:/app:ro",
            "-itv",
            r".\data:/data",
            "alpine",
            "ls",
            "-v",
            r"C:\x",
        ])
        .unwrap();
        assert_eq!(
            out,
            [
                "run",
                "--rm",
                "-v",
                "/mnt/c/Users/me/app:/app:ro",
                "-itv",
                "./data:/data",
                "alpine",
                "ls",
                "-v",
                r"C:\x",
            ]
        );
    }

    #[test]
    fn long_forms_rootfs_and_named_volumes() {
        let out = via_wsl(&[
            "run",
            r"--volume=D:\cache:/cache",
            "-v",
            "data:/data",
            "--rootfs",
            r"E:\root",
            "true",
        ])
        .unwrap();
        assert_eq!(
            out,
            [
                "run",
                "--volume=/mnt/d/cache:/cache",
                "-v",
                "data:/data",
                "--rootfs",
                "/mnt/e/root",
                "true",
            ]
        );
    }

    #[test]
    fn swarm_input_files_forward_to_wsl() {
        let args = [
            "create",
            "--with-registry-auth",
            "--name",
            "web",
            "-q",
            "-eVALUE=1",
            "registry.example/team/web",
            "arg",
        ]
        .map(str::to_owned);
        assert_eq!(
            super::service_registry_image(&args),
            Some("registry.example/team/web")
        );
        let args = ["create", "nginx", "--with-registry-auth"].map(str::to_owned);
        assert_eq!(super::service_registry_image(&args), None);
        assert_eq!(
            via_wsl(&[
                "stack",
                "up",
                "-c",
                r#""C:\app\base,one.yml",D:\app\more.yml"#,
                "-c=-",
                "site"
            ])
            .unwrap(),
            [
                "stack",
                "up",
                "-c",
                r#""/mnt/c/app/base,one.yml",/mnt/d/app/more.yml"#,
                "-c=-",
                "site"
            ]
        );
        assert_eq!(
            via_wsl(&["stack", "deploy", "-c", r"C:\app\compose.yml", "site"]).unwrap(),
            ["stack", "deploy", "-c", "/mnt/c/app/compose.yml", "site"]
        );
        assert_eq!(
            via_wsl(&[
                "secret",
                "create",
                "--label",
                "stage=local",
                "key",
                r"D:\input\key"
            ])
            .unwrap(),
            [
                "secret",
                "create",
                "--label",
                "stage=local",
                "key",
                "/mnt/d/input/key"
            ]
        );
        assert_eq!(
            via_wsl(&["config", "create", "settings", "-"]).unwrap(),
            ["config", "create", "settings", "-"]
        );
    }

    #[test]
    fn load_and_save_files() {
        assert_eq!(
            via_wsl(&["load", "-qi", r"C:\images\a.tar"]).unwrap(),
            ["load", "-qi", "/mnt/c/images/a.tar"]
        );
        assert_eq!(
            via_wsl(&["save", "--output", r"out\a.tar", "alpine"]).unwrap(),
            ["save", "--output", "out/a.tar", "alpine"]
        );
        assert_eq!(
            via_wsl(&[
                "swarm",
                "ca",
                "--ca-cert",
                r"C:\swarm\ca.pem",
                r"--ca-key=C:\swarm\ca.key"
            ])
            .unwrap(),
            [
                "swarm",
                "ca",
                "--ca-cert",
                "/mnt/c/swarm/ca.pem",
                "--ca-key=/mnt/c/swarm/ca.key"
            ]
        );
        assert_eq!(
            via_wsl(&[
                "swarm",
                "worker-add",
                "lab",
                "worker",
                "--ssh-config",
                r"C:\ssh\config"
            ])
            .unwrap(),
            [
                "swarm",
                "worker-add",
                "lab",
                "worker",
                "--ssh-config",
                "/mnt/c/ssh/config"
            ]
        );
        assert_eq!(via_wsl(&["ps", "-a"]).unwrap(), ["ps", "-a"]);
    }

    #[test]
    fn build_context_dockerfile_and_export_files() {
        assert_eq!(
            via_wsl(&["build", "-t", "app", "-f", r"C:\src\Dockerfile", r"C:\src"]).unwrap(),
            [
                "build",
                "-t",
                "app",
                "-f",
                "/mnt/c/src/Dockerfile",
                "/mnt/c/src"
            ]
        );
        assert_eq!(
            via_wsl(&["build", "-q", "."]).unwrap(),
            ["build", "-q", "."]
        );
        assert_eq!(via_wsl(&["build", "-"]).unwrap(), ["build", "-"]);
        assert_eq!(
            via_wsl(&["export", "-o", r"out\c.tar", "c"]).unwrap(),
            ["export", "-o", "out/c.tar", "c"]
        );
    }

    #[test]
    fn network_paths_are_refused() {
        assert!(via_wsl(&["run", "-v", r"\\server\share:/data", "alpine"]).is_err());
    }
}

/// `podbag cri serve`.
#[cfg(target_os = "linux")]
fn cri(cmd: args::CriCmd) -> i32 {
    use podbag::cri::handlers::Handlers;
    use podbag::cri::service::{CgroupDriver, Options};
    let args::CriCmd::Serve {
        socket,
        cni_conf_dir,
        cni_bin_dir,
        cgroup_driver,
        runtime_handlers,
    } = cmd;
    let handlers = match runtime_handlers {
        Some(f) => match Handlers::load(&f) {
            Ok(h) => h,
            Err(e) => return image::report(&e),
        },
        None => Handlers::builtin(),
    };
    let options = Options {
        socket,
        cni_conf_dir,
        cni_bin_dirs: cni_bin_dir
            .split(':')
            .filter(|d| !d.is_empty())
            .map(Into::into)
            .collect(),
        cgroup_driver: match cgroup_driver {
            args::CgroupDriverArg::Cgroupfs => CgroupDriver::Cgroupfs,
            args::CgroupDriverArg::Systemd => CgroupDriver::Systemd,
        },
        handlers,
    };
    match podbag::cri::server::serve(options) {
        Ok(()) => 0,
        Err(e) => image::report(&e),
    }
}

/// `podbag cri serve` runs on Linux nodes only.
#[cfg(not(target_os = "linux"))]
fn cri(_cmd: args::CriCmd) -> i32 {
    image::report(&podbag::Error::new(
        podbag::ErrorKind::Unsupported,
        "podbag cri serve",
        "the CRI runs on Linux nodes, where the kubelet runs",
        "run it on a Linux machine",
    ))
}
