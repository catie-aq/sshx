//! A session link survives restarts: of the server (it forgets the session and the
//! client opens it again under the same name and key) and of the client (it comes back
//! under the link saved in its session directory).

use std::path::PathBuf;

use anyhow::Result;
use sshx::{controller::Controller, runner::Runner};
use sshx_core::rand_alphanumeric;
use tokio::time::{self, Duration};

use crate::common::*;

pub mod common;

/// A session directory of its own, removed when dropped.
struct SessionDir(PathBuf);

impl SessionDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("sshx-link-test-{}", rand_alphanumeric(8)));
        std::fs::create_dir_all(&dir).unwrap();
        SessionDir(dir)
    }
}

impl Drop for SessionDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn controller(server: &TestServer, dir: &SessionDir) -> Result<Controller> {
    Controller::new(
        &server.endpoint(),
        "",
        Runner::Echo,
        false,
        Some(dir.0.clone()),
        None,
        None,
        None,
    )
    .await
}

#[tokio::test]
async fn test_server_forgets_the_session_and_the_client_reopens_it() -> Result<()> {
    let server = TestServer::new().await;
    let dir = SessionDir::new();
    let mut controller = controller(&server, &dir).await?;
    let (name, url) = (controller.name().to_owned(), controller.url().to_owned());
    tokio::spawn(async move { controller.run().await });
    time::sleep(Duration::from_millis(300)).await;

    // What a server restart, or the expiry of a disconnected session, does.
    assert!(server.state().remove(&name));
    assert!(server.state().lookup(&name).is_none());

    for _ in 0..100 {
        if server.state().lookup(&name).is_some() {
            let saved = std::fs::read_to_string(dir.0.join("link.json"))?;
            assert!(saved.contains(&name), "link.json: {saved}");
            assert!(url.ends_with(&format!("/s/{name}#{}", url.split('#').nth(1).unwrap())));
            return Ok(());
        }
        time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the session was not re-opened under {name}");
}

#[tokio::test]
async fn test_a_restarted_client_comes_back_under_its_link() -> Result<()> {
    let server = TestServer::new().await;
    let dir = SessionDir::new();

    // Killed, not closed: the server still holds the session.
    let first = controller(&server, &dir).await?;
    let (name, key, url) = (
        first.name().to_owned(),
        first.encryption_key().to_owned(),
        first.url().to_owned(),
    );
    drop(first);
    assert!(server.state().lookup(&name).is_some());

    let second = controller(&server, &dir).await?;
    assert_eq!(second.name(), name);
    assert_eq!(second.encryption_key(), key);
    assert_eq!(second.url(), url);
    assert!(server.state().lookup(&name).is_some());

    // Closed: the same link again.
    second.close().await?;
    drop(second);
    let third = controller(&server, &dir).await?;
    assert_eq!(third.url(), url);
    third.close().await?;
    Ok(())
}

#[tokio::test]
async fn test_a_second_client_in_the_same_directory_gets_its_own_link() -> Result<()> {
    let server = TestServer::new().await;
    let dir = SessionDir::new();
    let first = controller(&server, &dir).await?;
    let saved = std::fs::read_to_string(dir.0.join("link.json"))?;

    let second = controller(&server, &dir).await?;
    assert_ne!(second.name(), first.name());
    assert_ne!(second.encryption_key(), first.encryption_key());
    assert!(
        server.state().lookup(first.name()).is_some(),
        "the first session was taken over"
    );
    assert_eq!(std::fs::read_to_string(dir.0.join("link.json"))?, saved);

    second.close().await?;
    first.close().await?;
    Ok(())
}

#[tokio::test]
async fn test_a_saved_link_is_not_used_on_another_server() -> Result<()> {
    let server = TestServer::new().await;
    let other = TestServer::new().await;
    let dir = SessionDir::new();
    let first = controller(&server, &dir).await?;
    let key = first.encryption_key().to_owned();
    first.close().await?;
    drop(first);

    let elsewhere = controller(&other, &dir).await?;
    assert_ne!(elsewhere.encryption_key(), key);
    elsewhere.close().await?;
    Ok(())
}
