use super::{Result, interpolate::Environment};
use std::path::{Path, PathBuf};
use std::{env, fs};
use yaml_serde::{Mapping, Value as Yaml};

#[derive(Debug, thiserror::Error)]
#[error("{}: {source}", path.display())]
pub(super) struct FileError {
    pub path: PathBuf,
    pub source: Box<dyn std::error::Error>,
}

fn find_yaml(dir: &Path, stem: &str) -> Result<Option<PathBuf>> {
    for ext in ["yaml", "yml"] {
        let path = dir.join(format!("{stem}.{ext}"));
        match path.try_exists() {
            Ok(true) => return Ok(Some(path)),
            Ok(false) => continue,
            Err(error) => {
                return Err(FileError {
                    path,
                    source: error.into(),
                }
                .into());
            }
        }
    }
    Ok(None)
}

fn discover() -> Result<Vec<PathBuf>> {
    let cwd = match env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => return Err(error.into()),
    };
    for dir in cwd.ancestors() {
        for prefix in ["compose", "docker-compose"] {
            let base = match find_yaml(dir, prefix) {
                Ok(Some(path)) => path,
                Ok(None) => continue,
                Err(error) => return Err(error),
            };
            return match find_yaml(dir, &format!("{prefix}.override")) {
                Ok(Some(extra)) => Ok(vec![base, extra]),
                Ok(None) => Ok(vec![base]),
                Err(error) => Err(error),
            };
        }
    }
    Err("no Compose file found, use -f FILE".into())
}

pub(super) fn load(
    mut paths: Vec<PathBuf>,
    env_files: &[PathBuf],
) -> Result<(PathBuf, Yaml, Environment<'static>)> {
    if paths.is_empty() {
        paths = match env::var_os("COMPOSE_FILE") {
            Some(value) => env::split_paths(&value).collect(),
            None => match discover() {
                Ok(paths) => paths,
                Err(error) => return Err(error),
            },
        };
    }
    let first = match paths.first() {
        Some(path) => path,
        None => return Err("missing Compose file".into()),
    };
    let mut dir = match std::path::absolute(first) {
        Ok(path) => path,
        Err(error) => return Err(error.into()),
    };
    if !dir.pop() {
        return Err("missing project directory".into());
    }
    let vars = match Environment::load(&dir, env_files) {
        Ok(vars) => vars,
        Err(error) => return Err(error),
    };
    let mut project = Yaml::Mapping(Mapping::new());
    for path in paths {
        match read_file(&path, &vars).and_then(|file| merge(&mut project, file, "")) {
            Ok(()) => continue,
            Err(source) => return Err(FileError { path, source }.into()),
        }
    }
    Ok((dir, project, vars))
}

fn read_file(path: &Path, vars: &Environment<'_>) -> Result<Yaml> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => return Err(error.into()),
    };
    let mut file: Yaml = match yaml_serde::from_str(&text) {
        Ok(file) => file,
        Err(error) => return Err(error.into()),
    };
    if !file.is_mapping() {
        return Err("expected a Compose mapping".into());
    }
    match vars.interpolate(&mut file) {
        Ok(()) => (),
        Err(error) => return Err(error),
    }
    let services = match file.get_mut("services") {
        Some(Yaml::Mapping(services)) => services,
        Some(_) => return Err("services must be a mapping".into()),
        None => return Ok(file),
    };
    for service in services.values_mut() {
        match normalize(service, vars) {
            Ok(()) => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(file)
}

fn normalize(service: &mut Yaml, vars: &Environment<'_>) -> Result<()> {
    let service = match service.as_mapping_mut() {
        Some(service) => service,
        None => return Err("expected a service mapping".into()),
    };
    match normalize_bindings(service, "environment", vars) {
        Ok(()) => (),
        Err(error) => return Err(error),
    }
    match service.get_mut("env_file") {
        Some(value @ (Yaml::String(_) | Yaml::Mapping(_))) => {
            *value = Yaml::Sequence(vec![std::mem::take(value)]);
        }
        Some(Yaml::Sequence(_)) | None => (),
        Some(_) => return Err("env_file requires a path or list".into()),
    }
    match service.get_mut("depends_on") {
        Some(Yaml::Sequence(keys)) => {
            let mut map = Mapping::new();
            for key in keys.drain(..) {
                let mut fields = Mapping::new();
                fields.insert("condition".into(), "service_started".into());
                map.insert(key, Yaml::Mapping(fields));
            }
            service.insert("depends_on".into(), Yaml::Mapping(map));
        }
        Some(_) | None => (),
    }
    match service.get_mut("build") {
        Some(build @ Yaml::String(_)) => {
            let mut fields = Mapping::new();
            fields.insert("context".into(), std::mem::take(build));
            *build = Yaml::Mapping(fields);
        }
        Some(Yaml::Mapping(build)) => return normalize_bindings(build, "args", vars),
        Some(_) => return Err("build requires a context path or mapping".into()),
        None => return Ok(()),
    }
    Ok(())
}

fn normalize_bindings(fields: &mut Mapping, key: &str, vars: &Environment<'_>) -> Result<()> {
    let value = match fields.get_mut(key) {
        Some(value) => value,
        None => return Ok(()),
    };
    let mut map = match std::mem::take(value) {
        Yaml::Mapping(map) => map,
        Yaml::Sequence(list) => {
            let mut map = Mapping::new();
            for item in list {
                let text = match item.as_str() {
                    Some(text) => text,
                    None => return Err(format!("expected NAME=VALUE in {key}").into()),
                };
                let (name, value) = match text.split_once('=') {
                    Some((name, value)) => (name, Yaml::from(value)),
                    None => (text, Yaml::Null),
                };
                map.insert(name.into(), value);
            }
            map
        }
        _ => return Err(format!("{key} must be a mapping or list").into()),
    };
    for (name, entry) in map.iter_mut() {
        let name = match name.as_str() {
            Some(name) if !name.is_empty() && !name.contains('=') => name,
            _ => return Err(format!("invalid key in {key}").into()),
        };
        if entry.is_null() {
            match vars.lookup(name) {
                Ok(Some(text)) => *entry = Yaml::from(text),
                Ok(None) => continue,
                Err(error) => return Err(error),
            }
        }
    }
    *value = Yaml::Mapping(map);
    Ok(())
}

fn merge(base: &mut Yaml, next: Yaml, field: &str) -> Result<()> {
    match (base, next) {
        (Yaml::Mapping(old), Yaml::Mapping(new)) => {
            for (key, value) in new {
                let name = match key.as_str() {
                    Some(name) => name,
                    None => return Err("expected a string key".into()),
                };
                match old.get_mut(&key) {
                    Some(previous) => match merge(previous, value, name) {
                        Ok(()) => continue,
                        Err(error) => return Err(error),
                    },
                    None => {
                        old.insert(key, value);
                    }
                }
            }
        }
        (Yaml::Sequence(old), Yaml::Sequence(new)) if field == "env_file" => old.extend(new),
        (Yaml::Sequence(old), Yaml::Sequence(new))
            if !matches!(field, "command" | "entrypoint" | "test") =>
        {
            let mut unique = Mapping::new();
            for item in old.drain(..).chain(new) {
                let key = match field {
                    "volumes" => match item.as_str().and_then(|s| s.split(':').nth(1)) {
                        Some(target) => Yaml::from(target),
                        None => return Err("use SOURCE:TARGET for volumes".into()),
                    },
                    "ports" => {
                        let port = match &item {
                            Yaml::String(text) => text.to_owned(),
                            Yaml::Number(n) => n.to_string(),
                            _ => return Err("expected a short-form port".into()),
                        };
                        match podbag::network::parse_publish_arg(&port) {
                            Ok(binding) => match yaml_serde::to_value(binding) {
                                Ok(key) => key,
                                Err(error) => return Err(error.into()),
                            },
                            Err(error) => return Err(error.into()),
                        }
                    }
                    _ => item.clone(),
                };
                unique.insert(key, item);
            }
            old.extend(unique.into_iter().map(|(_, value)| value));
        }
        (old, new) => *old = new,
    }
    Ok(())
}
