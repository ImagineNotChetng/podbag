use super::Result;
use super::project::{Condition, HASH, OWNER, Project, SERVICE, Service};
use podbag::client::{Client, Kind, podbag_program, registry_auth};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{self, IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

fn inspect(client: &Client, kind: Kind, name: &str) -> Result<Option<Value>> {
    match client.inspect(kind, name) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.status == 404 => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn id(value: &Value) -> Result<&str> {
    let id = value["Id"].as_str().ok_or("missing container ID")?;
    podbag::id::check(id)?;
    Ok(id)
}

impl Project {
    fn service(&self, key: &str) -> Result<&Service> {
        self.services
            .iter()
            .find(|s| s.key == key)
            .ok_or_else(|| format!("unknown service {key}").into())
    }

    fn container(&self, client: &Client, service: &Service) -> Result<Option<Value>> {
        let Some(container) = inspect(client, Kind::Containers, &service.name)? else {
            return Ok(None);
        };
        let labels = &container["Config"]["Labels"];
        if labels[OWNER] != self.name
            || labels[SERVICE] != service.key
            || container["Name"] != format!("/{}", service.name)
        {
            return Err(format!("{} does not belong to this service", service.name).into());
        }
        Ok(Some(container))
    }

    fn resources(&self, client: &Client, create: bool, volumes: bool) -> Result<()> {
        for (kind, keys) in [
            (Kind::Networks, &self.networks),
            (Kind::Volumes, &self.volumes),
        ] {
            if kind == Kind::Volumes && !volumes {
                continue;
            }
            for key in keys {
                let name = self.resource(key);
                match inspect(client, kind, &name)? {
                    Some(object) => {
                        if object["Name"] != name || object["Labels"][OWNER] != self.name {
                            return Err(format!(
                                "{} {name} does not belong to this project",
                                kind.segment()
                            )
                            .into());
                        }
                        if !create {
                            client.remove(kind, &name, false)?;
                        }
                    }
                    None if create => {
                        let body = json!({"Name": name, "Labels": {(OWNER): self.name}});
                        let path = format!("/{}/create", kind.segment());
                        let created = client.call("POST", &path, Some(&body))?;
                        if kind == Kind::Volumes && created["Labels"][OWNER] != self.name {
                            return Err(format!(
                                "volume {name} already exists outside this project"
                            )
                            .into());
                        }
                    }
                    None => {}
                }
            }
        }
        Ok(())
    }

    pub fn up(&self, client: &Client, one_off: Option<&Service>) -> Result<()> {
        let mut needed = BTreeSet::new();
        if let Some(target) = one_off {
            needed.insert(target.key.as_str());
            for service in self.services.iter().rev() {
                if needed.contains(service.key.as_str()) {
                    needed.extend(service.dependencies.keys().map(String::as_str));
                }
            }
        }
        self.resources(client, true, true)?;
        for service in &self.services {
            if one_off.is_some() && !needed.contains(service.key.as_str()) {
                continue;
            }
            for (key, dependency) in &service.dependencies {
                if dependency.condition == Condition::ServiceHealthy {
                    self.wait_healthy(client, self.service(key)?)?;
                }
            }
            if one_off.is_some_and(|target| target.key == service.key) {
                break;
            }
            match self.container(client, service)? {
                Some(current) => {
                    if current["Config"]["Labels"][HASH] != service.config["Labels"][HASH] {
                        return Err(format!(
                            "{} changed, run compose down before starting it again",
                            service.name
                        )
                        .into());
                    }
                    match current["State"]["Running"].as_bool() {
                        Some(true) => continue,
                        Some(false) => client.container_action(id(&current)?, "start")?,
                        None => return Err("missing container state".into()),
                    }
                }
                None => {
                    service.ensure_image(client)?;
                    client.run_config(&service.name, &service.config)?;
                }
            }
            writeln!(io::stderr().lock(), "{} started", service.name)?;
        }
        Ok(())
    }

    fn wait_healthy(&self, client: &Client, service: &Service) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let current = self
                .container(client, service)?
                .ok_or("dependency disappeared")?;
            let state = &current["State"];
            match state["Health"]["Status"].as_str() {
                Some("healthy") => return Ok(()),
                Some("starting") if state["Running"] == true && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(250));
                }
                _ => {
                    return Err(format!(
                        "{} is not healthy: {}",
                        service.name, state["Health"]["Status"]
                    )
                    .into());
                }
            }
        }
    }

    pub fn down(&self, client: &Client, volumes: bool, timeout: Option<u32>) -> Result<()> {
        let stop = match timeout {
            Some(seconds) => format!("stop?t={seconds}"),
            None => "stop".into(),
        };
        for service in self.services.iter().rev() {
            if let Some(current) = self.container(client, service)? {
                let id = id(&current)?;
                client.container_action(id, &stop)?;
                client.remove(Kind::Containers, id, false)?;
                writeln!(io::stderr().lock(), "{} removed", service.name)?;
            }
        }
        self.resources(client, false, volumes)
    }

    pub fn ps(&self, client: &Client, all: bool, format: Option<&str>) -> Result<()> {
        let mut rows = Vec::new();
        let mut out = io::stdout().lock();
        for service in &self.services {
            if let Some(current) = self.container(client, service)?
                && (all || current["State"]["Running"] == true)
            {
                let status = current["State"]["Status"]
                    .as_str()
                    .ok_or("missing container status")?;
                let image = current["Config"]["Image"]
                    .as_str()
                    .ok_or("missing container image")?;
                if let Some(template) = format {
                    let line = template
                        .replace("{{.Name}}", &service.name)
                        .replace("{{.Service}}", &service.key)
                        .replace("{{.Image}}", image)
                        .replace("{{.State}}", status)
                        .replace("{{.ID}}", id(&current)?);
                    if line.contains("{{") {
                        return Err("ps supports .Name, .Service, .Image, .State and .ID".into());
                    }
                    writeln!(out, "{line}")?;
                } else {
                    rows.push([
                        service.name.clone(),
                        service.key.clone(),
                        image.into(),
                        status.into(),
                    ]);
                }
            }
        }
        if format.is_none() {
            crate::table::write_table(
                &mut out,
                &["NAME", "SERVICE", "IMAGE", "STATE"],
                &rows,
                "  ",
            )?;
        }
        Ok(())
    }

    pub fn logs(&self, client: &Client, key: Option<&str>) -> Result<()> {
        let services = match key {
            Some(key) => std::slice::from_ref(self.service(key)?),
            None => &self.services,
        };
        let mut out = io::stdout().lock();
        for service in services {
            if let Some(current) = self.container(client, service)? {
                for line in client.logs(id(&current)?, usize::MAX, false)? {
                    writeln!(out, "{} | {}", service.key, line?)?;
                }
            }
        }
        Ok(())
    }

    pub fn exec(
        &self,
        client: &Client,
        key: &str,
        command: Vec<String>,
        no_tty: bool,
    ) -> Result<()> {
        let current = self
            .container(client, self.service(key)?)?
            .ok_or("service is not running")?;
        let mut exec = Command::new(podbag_program());
        exec.args(["exec", "-i"]);
        if !no_tty && io::stdin().is_terminal() {
            exec.arg("-t");
        }
        Err(exec.arg(id(&current)?).args(command).exec().into())
    }

    pub fn run_once(&self, client: &Client, key: &str, command: Vec<String>) -> Result<()> {
        let service = self.service(key)?;
        self.up(client, Some(service))?;
        service.ensure_image(client)?;
        let mut config = service.config.clone();
        if !command.is_empty() {
            config["Cmd"] = json!(command);
        }
        config["HostConfig"]["AutoRemove"] = json!(true);
        config["HostConfig"]["RestartPolicy"] = json!({"Name": "no"});
        config["HostConfig"]["PortBindings"] = json!({});
        if let Some(endpoints) = config["NetworkingConfig"]["EndpointsConfig"].as_object_mut() {
            for endpoint in endpoints.values_mut() {
                endpoint["Aliases"] = json!([]);
            }
        }
        let id = client.create_container("", &config)?;
        let error = Command::new(podbag_program())
            .args(["start", "-a", &id])
            .exec();
        client
            .remove(Kind::Containers, &id, false)
            .map_err(|cleanup| format!("{error}, cannot remove {id}: {cleanup}"))?;
        Err(error.into())
    }
}

impl Service {
    fn ensure_image(&self, client: &Client) -> Result<()> {
        if inspect(client, Kind::Images, &self.image)?.is_none() {
            let auth = registry_auth(&self.image);
            client.pull_auth(&self.image, auth.as_deref(), |_| {})?;
        }
        Ok(())
    }
}
