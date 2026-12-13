use super::{Project, Result};
use podbag::client::fake::{FakeEngine, json};
use serde_json::json;
use std::io::Write;

fn project() -> Result<Project> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(
        b"services:
  web:
    image: alpine
    volumes: [data:/srv]
volumes:
  data: {}
",
    )?;
    Project::load(Some(file.path().into()), Some("test".into()))
}

#[test]
fn down_does_not_remove_a_foreign_volume() -> Result<()> {
    let engine = FakeEngine::start(|_, path| match path {
        "/volumes/test_data" => json(
            200,
            json!({"Name":"test_data","Labels":{"io.podbag.compose.project":"other"}}),
        ),
        _ => json(404, json!({})),
    });
    let error = match project()?.down(&engine.client, true, None) {
        Err(error) => error,
        Ok(()) => return Err("accepted a foreign volume".into()),
    };
    assert!(
        error.to_string().contains("test_data does not belong"),
        "{error}"
    );
    assert!(
        engine
            .requests()
            .iter()
            .all(|line| line.starts_with("GET "))
    );
    Ok(())
}

#[test]
fn down_does_not_stop_an_unlabelled_container() -> Result<()> {
    let engine =
        FakeEngine::start(|_, _| json(200, json!({"Name":"/test-web-1","Config":{"Labels":{}}})));
    let error = match project()?.down(&engine.client, false, Some(0)) {
        Err(error) => error,
        Ok(()) => return Err("accepted an unrelated container".into()),
    };
    assert!(
        error.to_string().contains("test-web-1 does not belong"),
        "{error}"
    );
    assert_eq!(engine.requests(), ["GET /containers/test-web-1/json"]);
    Ok(())
}

#[test]
fn failed_start_reports_the_start_and_cleanup_errors() -> Result<()> {
    let engine = FakeEngine::start(|method, path| match (method, path) {
        ("GET", "/images/alpine/json") => json(200, json!({})),
        ("GET", _) => json(404, json!({})),
        ("POST", "/networks/create") => json(201, json!({"Id":"network"})),
        ("POST", "/volumes/create") => {
            json(201, json!({"Labels":{"io.podbag.compose.project":"test"}}))
        }
        ("POST", "/containers/create?name=test-web-1") => json(201, json!({"Id":"abc"})),
        ("POST", "/containers/abc/start") => json(500, json!({"message":"port in use"})),
        ("DELETE", "/containers/abc?force=1") => json(500, json!({"message":"cleanup failed"})),
        _ => json(400, json!({"message":"unexpected request"})),
    });
    let error = match project()?.up(&engine.client, None) {
        Err(error) => error.to_string(),
        Ok(()) => return Err("startup unexpectedly succeeded".into()),
    };
    assert!(
        error.contains("port in use") && error.contains("cleanup failed"),
        "{error}"
    );
    Ok(())
}
