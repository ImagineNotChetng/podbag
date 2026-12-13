mod build;
mod files;
mod interpolate;
mod project;
mod runtime;

use clap::{Parser, Subcommand};
use podbag::client::{Client, Endpoint, find_docker_cli, podbag_program};
use project::{Project, Selection};
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(
    name = "podbag compose",
    bin_name = "podbag compose",
    about = "Build and run Compose projects directly with Podbag"
)]
struct Options {
    /// Merge Compose files in the order given
    #[arg(short, long)]
    file: Vec<PathBuf>,
    /// Load variables for interpolation (repeatable)
    #[arg(long)]
    env_file: Vec<PathBuf>,
    /// Enable a profile (repeatable), or * for all profiles
    #[arg(long)]
    profile: Vec<String>,
    /// Override the project name
    #[arg(short, long)]
    project_name: Option<String>,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Show the built-in Compose version
    Version,
    /// Validate and print the project without contacting the engine
    Config {
        #[arg(long)]
        services: bool,
        #[arg(long, conflicts_with = "services")]
        profiles: bool,
        #[arg(short, long, conflicts_with_all = ["services", "profiles"])]
        quiet: bool,
    },
    /// Build all services or just the ones named
    Build {
        #[arg(long)]
        no_cache: bool,
        #[arg(long)]
        pull: bool,
        services: Vec<String>,
    },
    /// Start the project in the background
    Up {
        #[arg(short, long, required = true)]
        detach: bool,
        /// Rebuild images before starting containers
        #[arg(long)]
        build: bool,
        services: Vec<String>,
    },
    /// Stop and remove project containers and networks
    Down {
        #[arg(short, long)]
        volumes: bool,
        #[arg(short, long)]
        timeout: Option<u32>,
    },
    /// List project containers
    Ps {
        #[arg(short, long)]
        all: bool,
        /// Print fields such as {{.Service}} and {{.State}}
        #[arg(long)]
        format: Option<String>,
    },
    /// Print service logs
    Logs { service: Option<String> },
    /// Run a command in a project container
    Exec {
        #[arg(short = 'T', long)]
        no_tty: bool,
        service: String,
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Run a service once and remove it on exit
    Run {
        #[arg(long, required = true)]
        rm: bool,
        service: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
}

pub fn run(args: Vec<OsString>) -> i32 {
    match dispatch(args) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("podbag compose: {error}");
            1
        }
    }
}

fn dispatch(args: Vec<OsString>) -> Result<()> {
    match plugin() {
        Ok(Some(mut docker)) => return Err(docker.args(args).exec().into()),
        Ok(None) => (),
        Err(error) => return Err(error),
    }
    let options = Options::parse_from(std::iter::once(OsString::from("compose")).chain(args));
    if matches!(options.action, Action::Version) {
        return match writeln!(
            io::stdout().lock(),
            "Podbag Compose {}",
            env!("CARGO_PKG_VERSION")
        ) {
            Ok(()) => Ok(()),
            Err(error) => Err(error.into()),
        };
    }
    let targets = match &options.action {
        Action::Build { services, .. } | Action::Up { services, .. } => services.as_slice(),
        Action::Run { service, .. }
        | Action::Exec { service, .. }
        | Action::Logs {
            service: Some(service),
        } => std::slice::from_ref(service),
        _ => &[],
    };
    let selection = Selection {
        profiles: &options.profile,
        targets,
        list_profiles: matches!(options.action, Action::Config { profiles: true, .. }),
    };
    let project = match Project::load(
        options.file,
        &options.env_file,
        options.project_name,
        selection,
    ) {
        Ok(project) => project,
        Err(error) => return Err(error),
    };
    match &options.action {
        Action::Config {
            services,
            profiles,
            quiet,
        } => {
            let mut out = io::stdout().lock();
            let mut line = |name: &String| writeln!(out, "{name}");
            let result = if *profiles {
                project.profiles.iter().try_for_each(line)
            } else if *services {
                project
                    .services
                    .iter()
                    .try_for_each(|service| line(&service.key))
            } else if *quiet {
                return Ok(());
            } else {
                match yaml_serde::to_writer(&mut out, &project.source) {
                    Ok(()) => Ok(()),
                    Err(error) => return Err(error.into()),
                }
            };
            match result {
                Ok(()) => (),
                Err(error) => return Err(error.into()),
            }
            return match out.flush() {
                Ok(()) => Ok(()),
                Err(error) => Err(error.into()),
            };
        }
        Action::Build {
            services,
            no_cache,
            pull,
        } => return project.build(services, *no_cache, *pull),
        Action::Up { build: true, .. } => match project.build(&[], false, false) {
            Ok(()) => (),
            Err(error) => return Err(error),
        },
        _ => (),
    }
    if project.services.is_empty() {
        return Err("no services selected, enable a profile with --profile".into());
    }
    let program = podbag_program();
    let endpoint = match Endpoint::podbag_default(&program) {
        Ok(endpoint) => endpoint,
        Err(error) => return Err(error.into()),
    };
    let client = match endpoint.ensure_running(&program, true) {
        Ok(()) => Client::new(endpoint),
        Err(error) => return Err(error.into()),
    };
    match options.action {
        Action::Up { .. } => project.up(&client, None),
        Action::Down { volumes, timeout } => project.down(&client, volumes, timeout),
        Action::Ps { all, format } => project.ps(&client, all, format.as_deref()),
        Action::Logs { service } => project.logs(&client, service.as_deref()),
        Action::Exec {
            service,
            command,
            no_tty,
        } => project.exec(&client, &service, command, no_tty),
        Action::Run {
            service, command, ..
        } => project.run_once(&client, &service, command),
        Action::Build { .. } | Action::Version | Action::Config { .. } => Ok(()),
    }
}

fn plugin() -> Result<Option<Command>> {
    let required = match std::env::var("PODBAG_COMPOSE_PROVIDER") {
        Ok(value) if value == "native" => return Ok(None),
        Ok(value) if value == "docker" => true,
        Err(std::env::VarError::NotPresent) => false,
        _ => return Err("set PODBAG_COMPOSE_PROVIDER to native or docker".into()),
    };
    let docker = match find_docker_cli() {
        Some(path) => path,
        None if required => return Err("Docker CLI not found".into()),
        None => return Ok(None),
    };
    let mut host = OsString::from("unix://");
    host.push(crate::dockerctx::podbag_socket()?);
    let compose = || {
        let mut cmd = Command::new(&docker);
        cmd.arg("--host")
            .arg(&host)
            .arg("compose")
            .env_remove("DOCKER_HOST")
            .env_remove("DOCKER_CONTEXT")
            .env_remove("DOCKER_TLS")
            .env_remove("DOCKER_TLS_VERIFY")
            .env_remove("DOCKER_CERT_PATH");
        cmd
    };
    if required {
        return Ok(Some(compose()));
    }
    let status = compose()
        .arg("version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    match status.code() {
        Some(0) => Ok(Some(compose())),
        Some(_) => Ok(None),
        None => Err(format!("Docker Compose version check failed: {status}").into()),
    }
}

#[cfg(test)]
mod tests;
