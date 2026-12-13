use super::{
    Result,
    build::Build,
    files,
    interpolate::{EnvFile, Environment},
};
use podbag::health::{HealthSettings, parse_duration};
use podbag::image::{reference::Reference, registry::sha256_hex};
use podbag::{network, restart::RestartPolicy, volume};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::{Path, PathBuf};
use yaml_serde::{Mapping, Value as Yaml};

pub(super) const OWNER: &str = "io.podbag.compose.project";
pub(super) const SERVICE: &str = "io.podbag.compose.service";
pub(super) const HASH: &str = "io.podbag.compose.config";

#[derive(Default)]
pub(super) struct Selection<'a> {
    pub profiles: &'a [String],
    pub targets: &'a [String],
    pub list_profiles: bool,
}

pub(super) struct Project {
    pub profiles: BTreeSet<String>,
    pub name: String,
    pub services: Vec<Service>,
    pub networks: BTreeSet<String>,
    pub volumes: BTreeSet<String>,
    pub source: Yaml,
}

pub(super) struct Service {
    pub key: String,
    pub name: String,
    pub image: String,
    pub build: Option<Build>,
    pub config: Value,
    pub dependencies: BTreeMap<String, Dependency>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "version")]
    _version: Option<serde::de::IgnoredAny>,
    name: Option<String>,
    services: BTreeMap<String, Definition>,
    #[serde(default)]
    networks: BTreeMap<String, Option<Empty>>,
    #[serde(default)]
    volumes: BTreeMap<String, Option<Empty>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Definition {
    image: Option<String>,
    build: Option<Build>,
    container_name: Option<String>,
    command: Option<Command>,
    entrypoint: Option<Command>,
    profiles: Vec<String>,
    env_file: Vec<EnvFile>,
    environment: Mapping,
    working_dir: Option<String>,
    hostname: Option<String>,
    user: Option<String>,
    read_only: bool,
    ports: Vec<Yaml>,
    volumes: Vec<String>,
    tmpfs: Vec<String>,
    networks: Vec<String>,
    depends_on: BTreeMap<String, Dependency>,
    restart: String,
    stop_grace_period: Option<String>,
    healthcheck: Option<Healthcheck>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Command {
    Text(String),
    Args(Vec<Yaml>),
}

fn scalar(value: Yaml) -> Result<String> {
    match value {
        Yaml::String(text) => Ok(text),
        Yaml::Number(number) => Ok(number.to_string()),
        Yaml::Bool(value) => Ok(value.to_string()),
        _ => Err("expected a string, number or boolean".into()),
    }
}

impl Command {
    fn args(self) -> Result<Vec<String>> {
        match self {
            Self::Text(text) => shlex::split(&text).ok_or_else(|| "invalid command quoting".into()),
            Self::Args(args) => args.into_iter().map(scalar).collect(),
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Dependency {
    pub condition: Condition,
}

#[derive(Deserialize, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Condition {
    #[default]
    ServiceStarted,
    ServiceHealthy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Healthcheck {
    test: Command,
    interval: Option<String>,
    timeout: Option<String>,
    retries: Option<u32>,
    start_period: Option<String>,
    start_interval: Option<String>,
}

impl Healthcheck {
    fn config(self) -> Result<Value> {
        let millis =
            |text: String| -> Result<u64> { Ok(parse_duration(&text)?.as_millis().try_into()?) };
        let settings = HealthSettings {
            test: match self.test {
                Command::Text(text) => vec!["CMD-SHELL".into(), text],
                args => args.args()?,
            },
            interval_ms: self.interval.map(millis).transpose()?,
            timeout_ms: self.timeout.map(millis).transpose()?,
            retries: self.retries,
            start_period_ms: self.start_period.map(millis).transpose()?,
            start_interval_ms: self.start_interval.map(millis).transpose()?,
        };
        podbag::health::resolve(Some(&settings), None)?;
        Ok(settings.to_docker())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("service {key}: {source}")]
struct ServiceError {
    key: String,
    source: Box<dyn std::error::Error>,
}

fn valid_profile(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

impl Selection<'_> {
    fn active_profiles(&self, vars: &Environment<'_>) -> Result<BTreeSet<String>> {
        let mut active: BTreeSet<_> = self.profiles.iter().cloned().collect();
        if active.is_empty() {
            match vars.lookup("COMPOSE_PROFILES") {
                Ok(Some(names)) => active.extend(
                    names
                        .split(',')
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(String::from),
                ),
                Ok(None) => (),
                Err(error) => return Err(error),
            }
        }
        for name in &active {
            if name != "*" && !valid_profile(name) {
                return Err(format!("invalid profile {name:?}").into());
            }
        }
        Ok(active)
    }
}

impl File {
    fn select(
        &mut self,
        selection: Selection<'_>,
        vars: &Environment<'_>,
    ) -> Result<BTreeSet<String>> {
        let mut profiles = BTreeSet::new();
        for (key, service) in &self.services {
            for name in &service.profiles {
                if !valid_profile(name) {
                    return Err(format!("{key}: invalid profile {name:?}").into());
                }
                profiles.insert(name.clone());
            }
        }
        if selection.list_profiles {
            self.services.clear();
            return Ok(profiles);
        }
        let mut active = match selection.active_profiles(vars) {
            Ok(active) => active,
            Err(error) => return Err(error),
        };
        for key in selection.targets {
            match self.services.get(key) {
                Some(service) => active.extend(service.profiles.iter().cloned()),
                None => return Err(format!("unknown service {key}").into()),
            }
        }
        let all = active.contains("*");
        let enabled = |service: &Definition| {
            all || service.profiles.is_empty()
                || service.profiles.iter().any(|p| active.contains(p))
        };
        let mut pending: Vec<&str> = selection.targets.iter().map(String::as_str).collect();
        if pending.is_empty() {
            for (key, service) in &self.services {
                if enabled(service) {
                    pending.push(key);
                }
            }
        }
        let mut needed = BTreeSet::new();
        loop {
            let key = match pending.pop() {
                Some(key) => key,
                None => break,
            };
            if needed.contains(key) {
                continue;
            }
            match self.services.get(key) {
                Some(service) if enabled(service) => {
                    pending.extend(service.depends_on.keys().map(String::as_str))
                }
                Some(_) => {
                    return Err(format!("dependency {key} is disabled by its profiles").into());
                }
                None => return Err(format!("unknown service {key}").into()),
            }
            needed.insert(key.to_owned());
        }
        self.services.retain(|key, _| needed.contains(key));
        Ok(profiles)
    }

    fn resolve_services(
        &mut self,
        dir: &Path,
        vars: &Environment<'_>,
        source: &mut Yaml,
    ) -> Result<()> {
        let services = match source.get_mut("services").and_then(Yaml::as_mapping_mut) {
            Some(services) => services,
            None => return Err("expected a services mapping".into()),
        };
        let filtered = self.services.len() != services.len();
        if filtered {
            services.retain(|key, _| key.as_str().is_some_and(|s| self.services.contains_key(s)));
            let mut networks = BTreeSet::new();
            let mut volumes = BTreeSet::new();
            for service in self.services.values() {
                networks.extend(&service.networks);
                for mount in &service.volumes {
                    match mount.split_once(':') {
                        Some((key, _)) => volumes.insert(key),
                        None => return Err("use SOURCE:TARGET for volumes".into()),
                    };
                }
            }
            self.networks.retain(|key, _| networks.contains(key));
            self.volumes.retain(|key, _| volumes.contains(key.as_str()));
        }
        for (key, service) in &mut self.services {
            if service.env_file.is_empty() {
                continue;
            }
            match vars.service(dir, &service.env_file, &mut service.environment) {
                Ok(()) => (),
                Err(source) => {
                    return Err(ServiceError {
                        key: key.clone(),
                        source,
                    }
                    .into());
                }
            }
            match services
                .get_mut(key.as_str())
                .and_then(Yaml::as_mapping_mut)
            {
                Some(fields) => {
                    fields.remove("env_file");
                    fields.insert(
                        "environment".into(),
                        Yaml::Mapping(service.environment.clone()),
                    );
                }
                None => return Err(format!("missing service {key}").into()),
            }
        }
        if filtered {
            for (field, active) in [("networks", &self.networks), ("volumes", &self.volumes)] {
                match source.get_mut(field).and_then(Yaml::as_mapping_mut) {
                    Some(map) => map.retain(|key, _| {
                        key.as_str().is_some_and(|name| active.contains_key(name))
                    }),
                    None => continue,
                }
            }
        }
        Ok(())
    }
}

impl Project {
    pub fn load(
        paths: Vec<PathBuf>,
        env_files: &[PathBuf],
        name: Option<String>,
        selection: Selection<'_>,
    ) -> Result<Self> {
        let (dir, mut source, vars) = match files::load(paths, env_files) {
            Ok(loaded) => loaded,
            Err(error) => return Err(error),
        };
        let mut file = match File::deserialize(&source) {
            Ok(file) => file,
            Err(error) => return Err(error.into()),
        };
        if file.services.is_empty() {
            return Err("no services defined".into());
        }
        let profiles = match file.select(selection, &vars) {
            Ok(profiles) => profiles,
            Err(error) => return Err(error),
        };
        match file.resolve_services(&dir, &vars, &mut source) {
            Ok(()) => (),
            Err(error) => return Err(error),
        }
        let name = match name
            .map(Into::into)
            .or_else(|| env::var_os("COMPOSE_PROJECT_NAME"))
        {
            Some(value) => value.into_string().map_err(|_| "invalid project name")?,
            None => match file.name {
                Some(name) => name,
                None => dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or("set a project name with -p")?
                    .to_ascii_lowercase()
                    .trim_start_matches(['-', '_'])
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                    .collect(),
            },
        };
        if !name.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Err(format!(
                "invalid project name {name:?}, use -p with lowercase letters, digits, - or _"
            )
            .into());
        }
        let mut project = Self {
            name,
            profiles,
            services: Vec::new(),
            networks: file.networks.into_keys().collect(),
            volumes: file.volumes.into_keys().collect(),
            source,
        };
        let mut pending = BTreeMap::new();
        let mut names = BTreeSet::new();
        for (key, def) in file.services {
            let service = match project.service_config(&key, def, &dir) {
                Ok(service) => service,
                Err(source) => return Err(ServiceError { key, source }.into()),
            };
            if !names.insert(service.name.clone()) {
                return Err(format!("duplicate container name {}", service.name).into());
            }
            pending.insert(key, service);
        }
        for network in &project.networks {
            network::check_name(&project.resource(network))?;
        }
        for volume in &project.volumes {
            volume::check_name(&project.resource(volume))?;
        }
        project.services = ordered_services(pending)?;
        Ok(project)
    }

    pub fn resource(&self, key: &str) -> String {
        format!("{}_{key}", self.name)
    }

    fn bind(&self, mount: &str, dir: &Path) -> Result<String> {
        let (source, rest) = mount
            .split_once(':')
            .ok_or("use SOURCE:TARGET for volumes")?;
        let source = match source {
            path if path.starts_with(['/', '.']) => dir
                .join(path)
                .into_os_string()
                .into_string()
                .map_err(|_| "bind path is not UTF-8")?,
            key if self.volumes.contains(key) => self.resource(key),
            other => return Err(format!("unknown volume {other}").into()),
        };
        let bind = format!("{source}:{rest}");
        volume::parse_volume_arg(&bind)?;
        Ok(bind)
    }

    fn service_config(&mut self, key: &str, def: Definition, dir: &Path) -> Result<Service> {
        network::check_alias(key)?;
        let build = match def.build {
            Some(mut build) => match build.resolve(dir) {
                Ok(()) => Some(build),
                Err(error) => return Err(error),
            },
            None => None,
        };
        let image = match def.image {
            Some(image) => image,
            None if build.is_some() => format!("{}-{}", self.name, key.to_ascii_lowercase()),
            None => return Err("expected image or build".into()),
        };
        match Reference::parse(&image) {
            Ok(reference) if build.is_some() && reference.digest.is_some() => {
                return Err("a build needs an image tag, not a digest".into());
            }
            Ok(_) => (),
            Err(error) => return Err(error.into()),
        }
        let name = match def.container_name {
            Some(name) => name,
            None => format!("{}-{key}-1", self.name),
        };
        podbag::check_container_name(&name)?;
        let mut networks = def.networks;
        if networks.is_empty() {
            networks.push("default".into());
        }
        let mut endpoints = BTreeMap::new();
        let primary = self.resource(networks.first().ok_or("missing network")?);
        for network in networks {
            if network == "default" {
                self.networks.insert(network.clone());
            } else if !self.networks.contains(&network) {
                return Err(format!("unknown network {network}").into());
            }
            endpoints.insert(self.resource(&network), json!({"Aliases": [key, name]}));
        }
        let binds = def
            .volumes
            .iter()
            .map(|mount| self.bind(mount, dir))
            .collect::<Result<Vec<_>>>()?;
        let mut tmpfs = BTreeMap::new();
        for spec in &def.tmpfs {
            match volume::parse_tmpfs_arg(spec)? {
                volume::MountRequest::Tmpfs { target, options } => {
                    tmpfs.insert(target, options);
                }
                _ => return Err(format!("invalid tmpfs {spec:?}").into()),
            }
        }
        let ports = def
            .ports
            .into_iter()
            .map(|port| Ok(network::parse_publish_arg(&scalar(port)?)?))
            .collect::<Result<Vec<_>>>()?;
        let restart = def.restart.parse::<RestartPolicy>()?;
        let (policy, retries) = restart.docker();
        let timeout = def
            .stop_grace_period
            .as_deref()
            .map(parse_duration)
            .transpose()?
            .map(|d| i64::try_from(d.as_nanos().div_ceil(1_000_000_000)))
            .transpose()?;
        let environment = match bindings(Yaml::Mapping(def.environment)) {
            Ok(values) => values,
            Err(error) => return Err(error.into()),
        };
        let mut config = json!({
            "Image": image,
            "Cmd": def.command.map(Command::args).transpose()?,
            "Entrypoint": def.entrypoint.map(Command::args).transpose()?,
            "Env": environment,
            "WorkingDir": def.working_dir,
            "User": def.user,
            "Hostname": def.hostname,
            "StopTimeout": timeout,
            "Healthcheck": def.healthcheck.map(Healthcheck::config).transpose()?,
            "Labels": { (OWNER): self.name, (SERVICE): key },
            "NetworkingConfig": {"EndpointsConfig": endpoints},
            "HostConfig": {
                "NetworkMode": primary, "ReadonlyRootfs": def.read_only,
                "RestartPolicy": {"Name": policy, "MaximumRetryCount": retries},
                "PortBindings": podbag::api::shapes::bound_ports(&ports, true),
                "Binds": binds, "Tmpfs": tmpfs,
            }
        });
        config["Labels"][HASH] = json!(sha256_hex(&serde_json::to_vec(&config)?));
        Ok(Service {
            key: key.into(),
            name,
            image,
            build,
            config,
            dependencies: def.depends_on,
        })
    }
}

pub(super) fn bindings<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Vec<String>, D::Error> {
    let entries = match BTreeMap::<String, Option<Yaml>>::deserialize(input) {
        Ok(entries) => entries,
        Err(error) => return Err(error),
    };
    let mut values = Vec::with_capacity(entries.len());
    for (name, value) in entries {
        match value {
            Some(value) => match scalar(value) {
                Ok(text) => values.push(format!("{name}={text}")),
                Err(error) => return Err(serde::de::Error::custom(error)),
            },
            None => continue,
        }
    }
    Ok(values)
}

fn ordered_services(mut pending: BTreeMap<String, Service>) -> Result<Vec<Service>> {
    let mut services = Vec::with_capacity(pending.len());
    let mut ready = BTreeSet::new();
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut remaining = BTreeMap::new();
    for (key, service) in &pending {
        if service.dependencies.is_empty() {
            ready.insert(key.clone());
        }
        remaining.insert(key.clone(), service.dependencies.len());
        for dependency in service.dependencies.keys() {
            dependents
                .entry(dependency.clone())
                .or_default()
                .push(key.clone());
        }
    }
    while let Some(key) = ready.pop_first() {
        services.push(pending.remove(&key).ok_or("missing service")?);
        if let Some(children) = dependents.remove(&key) {
            for child in children {
                let count = remaining
                    .get_mut(&child)
                    .ok_or("missing dependency count")?;
                *count -= 1;
                if *count == 0 {
                    ready.insert(child);
                }
            }
        }
    }
    if let Some((key, _)) = pending.first_key_value() {
        return Err(format!("dependency cycle blocking {key}").into());
    }
    Ok(services)
}
