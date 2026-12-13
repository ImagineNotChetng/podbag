use super::{Result, git};
use podbag::build::plan::{Packing, packing};
use serde::Deserialize;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(try_from = "String")]
pub(super) enum Context {
    Local(PathBuf),
    Http(String),
    Git {
        url: String,
        reference: String,
        subdir: PathBuf,
    },
}

impl Default for Context {
    fn default() -> Self {
        Self::Local(PathBuf::new())
    }
}

pub(super) fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

impl TryFrom<String> for Context {
    type Error = Box<dyn std::error::Error>;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        let (url, fragment) = match value.split_once('#') {
            Some(parts) => parts,
            None => (value.as_str(), ""),
        };
        let (url, git) = match url.strip_prefix("git+") {
            Some(url) if url.contains("://") => (url, true),
            _ => (url, false),
        };
        if podbag::image::archive_url(url) {
            let uri = match url.parse::<http::Uri>() {
                Ok(uri) if uri.host().is_some() => uri,
                Ok(_) => return Err("missing HTTP build context host".into()),
                Err(error) => return Err(error.into()),
            };
            if !git && !uri.path().trim_end_matches('/').ends_with(".git") {
                return Ok(Self::Http(url.into()));
            }
        } else if !url.starts_with("git://")
            && !url.starts_with("ssh://")
            && !url.starts_with("git@")
        {
            if value.contains("://") || value == "-" {
                return Err("unsupported build context".into());
            }
            return Ok(Self::Local(value.into()));
        }
        let (reference, subdir) = match fragment.split_once(':') {
            Some(parts) => parts,
            None => (fragment, ""),
        };
        let reference = match reference {
            "" => "HEAD",
            name if name.starts_with(['-', '+', '^']) || name.contains(['*', ' ', '\n', '\r']) => {
                return Err("invalid Git reference".into());
            }
            name => name,
        };
        let subdir = match subdir {
            "" | "." => PathBuf::new(),
            dir if relative(Path::new(dir)) => Path::new(dir).components().collect(),
            _ => return Err("Git subdirectory must be inside the context".into()),
        };
        Ok(Self::Git {
            url: url.into(),
            reference: reference.into(),
            subdir,
        })
    }
}

impl Context {
    pub fn input(&self, cmd: &mut Command, dockerfile: Option<&Path>) -> Result<()> {
        match self {
            Self::Local(path) => {
                cmd.arg(path);
                Ok(())
            }
            Self::Git {
                url,
                reference,
                subdir,
            } => remote_input(cmd, |file| git::archive(url, reference, subdir, file)),
            Self::Http(url) => remote_input(cmd, |file| download(url, file, dockerfile)),
        }
    }
}

fn remote_input(cmd: &mut Command, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let mut file = match tempfile::tempfile() {
        Ok(file) => file,
        Err(error) => return Err(error.into()),
    };
    match write(&mut file) {
        Ok(()) => (),
        Err(error) => return Err(error),
    }
    match file.flush().and_then(|()| file.rewind()) {
        Ok(()) => {
            cmd.arg("-").stdin(file);
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn download(url: &str, file: &mut File, dockerfile: Option<&Path>) -> Result<()> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .new_agent();
    let mut response = match agent.get(url).call() {
        Ok(response) if response.status().is_success() => response,
        Ok(response) => return Err(format!("HTTP {}", response.status()).into()),
        Err(error) => return Err(error.into()),
    };
    let mut reader = response.body_mut().with_config().limit(1 << 30).reader();
    let mut head = Vec::with_capacity(512);
    match reader.by_ref().take(512).read_to_end(&mut head) {
        Ok(0) => return Err("empty HTTP build context".into()),
        Ok(_) => (),
        Err(error) => return Err(error.into()),
    }
    let plain = packing(&head) == Packing::None;
    if plain && dockerfile.is_some() {
        return Err("a remote dockerfile path requires an archive".into());
    }
    const MAX_DOCKERFILE: u64 = 4 << 20;
    let limit = if plain { MAX_DOCKERFILE + 1 } else { u64::MAX };
    let mut input = head.as_slice().chain(reader).take(limit);
    match io::copy(&mut input, file) {
        Ok(size) if plain && size > MAX_DOCKERFILE => Err("remote Dockerfile exceeds 4 MiB".into()),
        Ok(_) => Ok(()),
        Err(error) => Err(error.into()),
    }
}
