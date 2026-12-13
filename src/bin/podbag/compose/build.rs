mod context;
mod git;

use super::Result;
use super::project::{Project, Service, bindings};
use context::Context;
use podbag::client::podbag_program;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Build {
    context: Context,
    dockerfile: Option<PathBuf>,
    #[serde(deserialize_with = "bindings")]
    args: Vec<String>,
    target: Option<String>,
    network: Option<String>,
    no_cache: bool,
    pull: bool,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum BuildError {
    #[error("cannot prepare build context for {service}: {source}")]
    Context {
        service: String,
        source: Box<dyn std::error::Error>,
    },
    #[error("cannot start the build for {service}: {source}")]
    Launch {
        service: String,
        source: std::io::Error,
    },
    #[error("build for {service} failed with {status}")]
    Failed { service: String, status: ExitStatus },
}

impl Build {
    pub fn resolve(&mut self, dir: &Path) -> Result<()> {
        match &mut self.context {
            Context::Local(path) => {
                *path = dir.join(&*path);
                self.dockerfile = self.dockerfile.take().map(|file| path.join(file));
                Ok(())
            }
            _ if self
                .dockerfile
                .as_deref()
                .is_some_and(|file| !context::relative(file)) =>
            {
                Err("dockerfile must be inside the remote context".into())
            }
            _ => Ok(()),
        }
    }

    pub fn run(&self, service: &Service, no_cache: bool, pull: bool) -> Result<()> {
        let mut cmd = Command::new(podbag_program());
        cmd.args(["build", "--tag", &service.image]);
        match &self.dockerfile {
            Some(path) => {
                cmd.arg("--file").arg(path);
            }
            None => (),
        }
        for arg in &self.args {
            cmd.arg("--build-arg").arg(arg);
        }
        for (flag, value) in [("--target", &self.target), ("--network", &self.network)] {
            match value {
                Some(value) => {
                    cmd.arg(flag).arg(value);
                }
                None => continue,
            }
        }
        if self.no_cache || no_cache {
            cmd.arg("--no-cache");
        }
        if self.pull || pull {
            cmd.arg("--pull");
        }
        match self.context.input(&mut cmd, self.dockerfile.as_deref()) {
            Ok(()) => (),
            Err(source) => {
                return Err(BuildError::Context {
                    service: service.key.clone(),
                    source,
                }
                .into());
            }
        }
        match cmd.status() {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(BuildError::Failed {
                service: service.key.clone(),
                status,
            }
            .into()),
            Err(source) => Err(BuildError::Launch {
                service: service.key.clone(),
                source,
            }
            .into()),
        }
    }
}

impl Project {
    pub fn build(&self, selected: &[String], no_cache: bool, pull: bool) -> Result<()> {
        for key in selected {
            match self.service(key) {
                Ok(service) if service.build.is_some() => continue,
                Ok(_) => return Err(format!("{key} has no build configuration").into()),
                Err(error) => return Err(error),
            }
        }
        for service in &self.services {
            if !selected.is_empty() && !selected.contains(&service.key) {
                continue;
            }
            let build = match &service.build {
                Some(build) => build,
                None => continue,
            };
            match build.run(service, no_cache, pull) {
                Ok(()) => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}
