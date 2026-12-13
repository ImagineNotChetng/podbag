use super::Result;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

#[derive(Debug, thiserror::Error)]
enum GitError {
    #[error("cannot fetch submodule {}: {source}", path.display())]
    Submodule {
        path: PathBuf,
        source: Box<dyn std::error::Error>,
    },
    #[error("cannot run git {operation}: {source}")]
    Launch {
        operation: &'static str,
        source: io::Error,
    },
    #[error("git {operation} failed with {status}")]
    Failed {
        operation: &'static str,
        status: ExitStatus,
    },
    #[error("{source}, cannot remove temporary repository: {cleanup}")]
    Cleanup {
        source: Box<dyn std::error::Error>,
        cleanup: io::Error,
    },
}

fn git(repo: &Path, operation: &'static str, args: &[&str], stdout: Stdio) -> Result<()> {
    let status = Command::new("git")
        .current_dir(repo)
        .env("GIT_DIR", ".git")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_ALLOW_PROTOCOL", "http:https:ssh:git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "core.hooksPath=/dev/null", operation])
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout)
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(GitError::Failed { operation, status }.into()),
        Err(source) => Err(GitError::Launch { operation, source }.into()),
    }
}

pub(super) fn archive(url: &str, reference: &str, subdir: &Path, file: &File) -> Result<()> {
    let repo = match tempfile::tempdir() {
        Ok(repo) => repo,
        Err(error) => return Err(error.into()),
    };
    let root = repo.path();
    let fetch = [
        "--quiet",
        "--depth=1",
        "--no-tags",
        "--no-recurse-submodules",
        "--",
        "origin",
        reference,
    ];
    let reset = ["--mixed", "--quiet", "--no-refresh", "FETCH_HEAD"];
    let result = git(root, "init", &["--quiet", "--template="], Stdio::null())
        .and_then(|()| git(root, "remote", &["add", "origin", url], Stdio::null()))
        .and_then(|()| git(root, "fetch", &fetch, Stdio::null()))
        .and_then(|()| git(root, "reset", &reset, Stdio::null()))
        .and_then(|()| pack(root, subdir, file));
    match (result, repo.close()) {
        (result, Ok(())) => result,
        (Ok(()), Err(error)) => Err(error.into()),
        (Err(source), Err(cleanup)) => Err(GitError::Cleanup { source, cleanup }.into()),
    }
}

fn git_output(repo: &Path, operation: &'static str, args: &[&str]) -> Result<BufReader<File>> {
    let mut input = match tempfile::tempfile() {
        Ok(input) => input,
        Err(error) => return Err(error.into()),
    };
    let output = match input.try_clone() {
        Ok(output) => output,
        Err(error) => return Err(error.into()),
    };
    match git(repo, operation, args, output.into()) {
        Ok(()) => (),
        Err(error) => return Err(error),
    }
    match input.rewind() {
        Ok(()) => Ok(BufReader::new(input)),
        Err(error) => Err(error.into()),
    }
}

fn modules(repo: &Path, subdir: &Path) -> Result<Vec<PathBuf>> {
    let mut listing = match git_output(repo, "ls-tree", &["-rz", "HEAD"]) {
        Ok(listing) => listing,
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    let mut entry = Vec::new();
    loop {
        entry.clear();
        match listing.read_until(0, &mut entry) {
            Ok(0) => return Ok(paths),
            Ok(_) => match entry.pop() {
                Some(0) => (),
                _ => return Err("incomplete Git tree entry".into()),
            },
            Err(error) => return Err(error.into()),
        }
        if !entry.starts_with(b"160000 ") {
            continue;
        }
        let text = match std::str::from_utf8(&entry) {
            Ok(text) => text,
            Err(error) => return Err(error.into()),
        };
        let path = match text.split_once('\t') {
            Some((_, path)) if super::context::relative(Path::new(path)) => Path::new(path),
            _ => return Err("invalid Git submodule path".into()),
        };
        if path.starts_with(subdir) || subdir.starts_with(path) {
            paths.push(path.to_owned());
        }
    }
}

struct Tree {
    repo: PathBuf,
    revision: String,
    prefix: String,
}

fn trees(root: &Path, subdir: &Path) -> Result<Vec<Tree>> {
    let context = root.join(subdir);
    let mut pending = vec![root.to_owned()];
    let mut trees = Vec::new();
    loop {
        let repo = match pending.pop() {
            Some(repo) => repo,
            None => return Ok(trees),
        };
        let inside = match context.strip_prefix(&repo) {
            Ok(dir) => dir,
            Err(_) => Path::new(""),
        };
        let paths = match modules(&repo, inside) {
            Ok(paths) => paths,
            Err(error) => return Err(error),
        };
        let descend = paths.iter().any(|path| inside.starts_with(path));
        for path in paths {
            let selector = format!(":(literal){}", path.display());
            let args = [
                "update",
                "--quiet",
                "--init",
                "--checkout",
                "--depth=1",
                "--",
                &selector,
            ];
            match git(&repo, "submodule", &args, Stdio::null()) {
                Ok(()) => (),
                Err(source) => return Err(GitError::Submodule { path, source }.into()),
            }
            pending.push(repo.join(path));
        }
        if descend {
            continue;
        }
        let revision = match inside.to_str() {
            Some("") => "HEAD".to_owned(),
            Some(dir) => format!("HEAD:{dir}"),
            None => return Err("Git subdirectory must be UTF-8".into()),
        };
        let prefix = match repo.strip_prefix(&context) {
            Ok(path) if !path.as_os_str().is_empty() => format!("--prefix={}/", path.display()),
            Ok(_) | Err(_) => "--prefix=".to_owned(),
        };
        trees.push(Tree {
            repo,
            revision,
            prefix,
        });
    }
}

fn pack(root: &Path, subdir: &Path, file: &File) -> Result<()> {
    let trees = match trees(root, subdir) {
        Ok(trees) => trees,
        Err(error) => return Err(error),
    };
    match trees.as_slice() {
        [] => return Err("empty Git context".into()),
        [tree] => {
            let output = match file.try_clone() {
                Ok(output) => output,
                Err(error) => return Err(error.into()),
            };
            return git(
                &tree.repo,
                "archive",
                &["--format=tar", &tree.revision],
                output.into(),
            );
        }
        _ => (),
    }
    let mut tar = tar::Builder::new(file);
    for tree in trees {
        let args = ["--format=tar", &tree.prefix, &tree.revision];
        match append(&tree.repo, &args, &mut tar) {
            Ok(()) => continue,
            Err(error) => return Err(error),
        }
    }
    match tar.finish() {
        Ok(()) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn append(repo: &Path, args: &[&str], tar: &mut tar::Builder<&File>) -> Result<()> {
    let mut archive = match git_output(repo, "archive", args) {
        Ok(input) => tar::Archive::new(input),
        Err(error) => return Err(error),
    };
    let entries = match archive.entries() {
        Ok(entries) => entries.raw(true),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return Err(error.into()),
        };
        match tar.append(&entry.header().clone(), entry) {
            Ok(()) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
