mod project;
mod runtime;

use clap::{Parser, Subcommand};
use podbag::client::{Client, Endpoint, find_docker_cli, podbag_program};
use project::Project;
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
    about = "Run image-based Compose projects directly with Podbag"
)]
struct Options {
    /// Read a Compose file instead of searching the current directory and its parents
    #[arg(short, long)]
    file: Option<PathBuf>,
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
        #[arg(short, long, conflicts_with = "services")]
        quiet: bool,
    },
    /// Start the project in the background
    Up {
        #[arg(short, long, required = true)]
        detach: bool,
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
    if let Some(mut docker) = plugin()? {
        return Err(docker.args(args).exec().into());
    }
    let options = Options::parse_from(std::iter::once(OsString::from("compose")).chain(args));
    if matches!(options.action, Action::Version) {
        writeln!(
            io::stdout().lock(),
            "Podbag Compose {}",
            env!("CARGO_PKG_VERSION")
        )?;
        return Ok(());
    }
    let project = Project::load(options.file, options.project_name)?;
    if let Action::Config { services, quiet } = options.action {
        let mut out = io::stdout().lock();
        if services {
            for service in &project.services {
                writeln!(out, "{}", service.key)?;
            }
        } else if !quiet {
            yaml_serde::to_writer(out, &project.source)?;
        }
        return Ok(());
    }
    let program = podbag_program();
    let endpoint = Endpoint::podbag_default(&program)?;
    endpoint.ensure_running(&program, true)?;
    let client = Client::new(endpoint);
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
        Action::Version | Action::Config { .. } => Ok(()),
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
