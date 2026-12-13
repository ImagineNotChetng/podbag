use super::Result;
use podbag::health::{HealthSettings, parse_duration};
use podbag::image::{reference::Reference, registry::sha256_hex};
use podbag::{network, restart::RestartPolicy, volume};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{env, fs};
use yaml_serde::Value as Yaml;

pub(super) const OWNER: &str = "io.podbag.compose.project";
pub(super) const SERVICE: &str = "io.podbag.compose.service";
pub(super) const HASH: &str = "io.podbag.compose.config";

pub(super) struct Project {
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
    image: String,
    container_name: Option<String>,
    command: Option<Command>,
    entrypoint: Option<Command>,
    environment: Option<ListOrMap<Option<Yaml>>>,
    working_dir: Option<String>,
    hostname: Option<String>,
    user: Option<String>,
    read_only: bool,
    ports: Vec<Yaml>,
    volumes: Vec<String>,
    tmpfs: Vec<String>,
    networks: Vec<String>,
    depends_on: Option<ListOrMap<Dependency>>,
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

#[derive(Deserialize)]
#[serde(untagged)]
enum ListOrMap<T> {
    List(Vec<String>),
    Map(BTreeMap<String, T>),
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

fn check_dollars(value: &mut Yaml) -> Result<()> {
    match value {
        Yaml::Mapping(map) => {
            for child in map.values_mut() {
                check_dollars(child)?;
            }
        }
        Yaml::Sequence(list) => {
            for child in list {
                check_dollars(child)?;
            }
        }
        Yaml::String(text) if text.contains('$') => {
            if text.split("$$").any(|part| part.contains('$')) {
                return Err(
                    "variable interpolation requires Docker Compose, use $$ for a literal dollar"
                        .into(),
                );
            }
            *text = text.replace("$$", "$");
        }
        _ => {}
    }
    Ok(())
}

fn discover() -> Result<PathBuf> {
    for dir in env::current_dir()?.ancestors() {
        for file in [
            "compose.yaml",
            "compose.yml",
            "docker-compose.yaml",
            "docker-compose.yml",
        ] {
            let path = dir.join(file);
            if path.try_exists()? {
                return Ok(path);
            }
        }
    }
    Err("no Compose file found, use -f FILE".into())
}

impl Project {
    pub fn load(path: Option<PathBuf>, name: Option<String>) -> Result<Self> {
        let path = match path {
            Some(path) => std::path::absolute(path)?,
            None => discover()?,
        };
        let dir = path.parent().ok_or("missing project directory")?;
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut source: Yaml = yaml_serde::from_str(&text)?;
        check_dollars(&mut source)?;
        let file = File::deserialize(&source)?;
        if file.services.is_empty() {
            return Err("no services defined".into());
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
            services: Vec::new(),
            networks: file.networks.into_keys().collect(),
            volumes: file.volumes.into_keys().collect(),
            source,
        };
        let mut pending = BTreeMap::new();
        let mut names = BTreeSet::new();
        for (key, def) in file.services {
            let service = project
                .service_config(&key, def, dir)
                .map_err(|e| format!("service {key}: {e}"))?;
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
        Reference::parse(&def.image)?;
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
        let dependencies = match def.depends_on {
            None => BTreeMap::new(),
            Some(ListOrMap::List(list)) => list
                .into_iter()
                .map(|k| (k, Dependency::default()))
                .collect(),
            Some(ListOrMap::Map(map)) => map,
        };
        let mut config = json!({
            "Image": def.image,
            "Cmd": def.command.map(Command::args).transpose()?,
            "Entrypoint": def.entrypoint.map(Command::args).transpose()?,
            "Env": environment(def.environment)?,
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
            image: def.image,
            config,
            dependencies,
        })
    }
}

fn environment(values: Option<ListOrMap<Option<Yaml>>>) -> Result<Vec<String>> {
    let entries = match values {
        None => return Ok(Vec::new()),
        Some(ListOrMap::List(list)) => list,
        Some(ListOrMap::Map(map)) => map
            .into_iter()
            .map(|(key, value)| match value {
                Some(value) => Ok(format!("{key}={}", scalar(value)?)),
                None => Ok(key),
            })
            .collect::<Result<_>>()?,
    };
    let mut env = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.is_empty() || entry.starts_with('=') {
            return Err("empty environment key".into());
        }
        if entry.contains('=') {
            env.push(entry);
            continue;
        }
        match env::var(&entry) {
            Ok(value) => env.push(format!("{entry}={value}")),
            Err(env::VarError::NotPresent) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(env)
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
            if !pending.contains_key(dependency) {
                return Err(format!("{key} depends on unknown service {dependency}").into());
            }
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
