use anyhow::{Context, Result};
use futures_util::StreamExt as FuturesStreamExt;
use sshx::{controller::Controller, encrypt::Encrypt, runner::Runner};
use sshx_core::{
    proto::{
        client_update::ClientMessage as GrpcClientMessage,
        server_update::ServerMessage,
        ClientUpdate, NewShell, OpenRequest, TerminalInput,
    },
    Sid, Uid,
};
use sshx_server::web::protocol::{WsClient, WsUploadChunk, WsWinsize};
use tokio::time::{self, Duration};
use tokio_stream::wrappers::UnboundedReceiverStream;

use crate::common::*;

pub mod common;

#[tokio::test]
async fn test_handshake() -> Result<()> {
    let server = TestServer::new().await;
    let controller = Controller::new(&server.endpoint(), "", Runner::Echo, false, None, None, None, None).await?;
    controller.close().await?;
    Ok(())
}

#[tokio::test]
async fn test_command() -> Result<()> {
    let server = TestServer::new().await;
    let runner = Runner::Shell("/bin/bash".into());
    let mut controller = Controller::new(&server.endpoint(), "", runner, false, None, None, None, None).await?;

    let session = server
        .state()
        .lookup(controller.name())
        .context("couldn't find session in server state")?;

    let updates = session.update_tx();
    let new_shell = NewShell { id: 1, x: 0, y: 0 };
    updates.send(ServerMessage::CreateShell(new_shell)).await?;

    let key = controller.encryption_key();
    let encrypt = Encrypt::new(key);
    let offset = 4242;
    let data = TerminalInput {
        id: 1,
        data: encrypt.segment(0x200000000, offset, b"ls\r\n").into(),
        offset,
    };
    updates.send(ServerMessage::Input(data)).await?;

    tokio::select! {
        _ = controller.run() => (),
        _ = time::sleep(Duration::from_millis(1000)) => (),
    };
    controller.close().await?;
    Ok(())
}

#[tokio::test]
async fn test_ws_missing() -> Result<()> {
    let server = TestServer::new().await;

    let bad_endpoint = format!("ws://{}/not/an/endpoint", server.local_addr());
    assert!(ClientSocket::connect(&bad_endpoint, "", None)
        .await
        .is_err());

    let mut s = ClientSocket::connect(&server.ws_endpoint("foobar"), "", None).await?;
    s.expect_close(4404).await;

    Ok(())
}

#[tokio::test]
async fn test_ws_basic() -> Result<()> {
    let server = TestServer::new().await;

    let mut controller = Controller::new(&server.endpoint(), "", Runner::Echo, false, None, None, None, None).await?;
    let name = controller.name().to_owned();
    let key = controller.encryption_key().to_owned();
    tokio::spawn(async move { controller.run().await });

    let mut s = ClientSocket::connect(&server.ws_endpoint(&name), &key, None).await?;
    s.flush().await;
    assert_eq!(s.user_id, Uid(1));

    s.send(WsClient::Create(0, 0)).await;
    s.flush().await;
    assert_eq!(s.shells.len(), 1);
    assert!(s.shells.contains_key(&Sid(1)));

    s.send(WsClient::Subscribe(Sid(1), 0)).await;
    assert_eq!(s.read(Sid(1)), "");

    s.send_input(Sid(1), b"hello!").await;
    s.flush().await;
    assert_eq!(s.read(Sid(1)), "hello!");

    s.send_input(Sid(1), b" 123").await;
    s.flush().await;
    assert_eq!(s.read(Sid(1)), "hello! 123");

    Ok(())
}

#[tokio::test]
async fn test_ws_resize() -> Result<()> {
    let server = TestServer::new().await;

    let mut controller = Controller::new(&server.endpoint(), "", Runner::Echo, false, None, None, None, None).await?;
    let name = controller.name().to_owned();
    let key = controller.encryption_key().to_owned();
    tokio::spawn(async move { controller.run().await });

    let mut s = ClientSocket::connect(&server.ws_endpoint(&name), &key, None).await?;

    s.send(WsClient::Move(Sid(1), None)).await; // error: does not exist yet!
    s.flush().await;
    assert_eq!(s.errors.len(), 1);

    s.send(WsClient::Create(0, 0)).await;
    s.flush().await;
    assert_eq!(s.shells.len(), 1);
    assert_eq!(*s.shells.get(&Sid(1)).unwrap(), WsWinsize::default());

    let new_size = WsWinsize {
        x: 42,
        y: 105,
        rows: 200,
        cols: 20,
    };
    s.send(WsClient::Move(Sid(1), Some(new_size))).await;
    s.send(WsClient::Move(Sid(2), Some(new_size))).await; // error: does not exist
    s.flush().await;
    assert_eq!(s.shells.len(), 1);
    assert_eq!(*s.shells.get(&Sid(1)).unwrap(), new_size);
    assert_eq!(s.errors.len(), 2);

    s.send(WsClient::Close(Sid(1))).await;
    s.flush().await;
    assert_eq!(s.shells.len(), 0);

    s.send(WsClient::Move(Sid(1), None)).await; // error: shell was closed
    s.flush().await;
    assert_eq!(s.errors.len(), 3);

    Ok(())
}

#[tokio::test]
async fn test_users_join() -> Result<()> {
    let server = TestServer::new().await;

    let mut controller = Controller::new(&server.endpoint(), "", Runner::Echo, false, None, None, None, None).await?;
    let name = controller.name().to_owned();
    let key = controller.encryption_key().to_owned();
    tokio::spawn(async move { controller.run().await });

    let endpoint = server.ws_endpoint(&name);
    let mut s1 = ClientSocket::connect(&endpoint, &key, None).await?;
    s1.flush().await;
    assert_eq!(s1.users.len(), 1);

    let mut s2 = ClientSocket::connect(&endpoint, &key, None).await?;
    s2.flush().await;
    assert_eq!(s2.users.len(), 2);

    drop(s2);
    let mut s3 = ClientSocket::connect(&endpoint, &key, None).await?;
    s3.flush().await;
    assert_eq!(s3.users.len(), 2);

    s1.flush().await;
    assert_eq!(s1.users.len(), 2);

    Ok(())
}

#[tokio::test]
async fn test_users_metadata() -> Result<()> {
    let server = TestServer::new().await;

    let mut controller = Controller::new(&server.endpoint(), "", Runner::Echo, false, None, None, None, None).await?;
    let name = controller.name().to_owned();
    let key = controller.encryption_key().to_owned();
    tokio::spawn(async move { controller.run().await });

    let endpoint = server.ws_endpoint(&name);
    let mut s = ClientSocket::connect(&endpoint, &key, None).await?;
    s.flush().await;
    assert_eq!(s.users.len(), 1);
    assert_eq!(s.users.get(&s.user_id).unwrap().cursor, None);

    s.send(WsClient::SetName("mr. foo".into())).await;
    s.send(WsClient::SetCursor(Some((40, 524)))).await;
    s.flush().await;
    let user = s.users.get(&s.user_id).unwrap();
    assert_eq!(user.name, "mr. foo");
    assert_eq!(user.cursor, Some((40, 524)));

    Ok(())
}


#[tokio::test]
async fn test_read_write_permissions() -> Result<()> {
    let server = TestServer::new().await;

    // create controller with read-only mode enabled
    let mut controller = Controller::new(&server.endpoint(), "", Runner::Echo, true, None, None, None, None).await?;
    let name = controller.name().to_owned();
    let key = controller.encryption_key().to_owned();
    let write_url = controller
        .write_url()
        .expect("Should have write URL when enable_readers is true")
        .to_string();

    tokio::spawn(async move { controller.run().await });

    let write_password = write_url
        .split(',')
        .nth(1)
        .expect("Write URL should contain password");

    // connect with write access
    let mut writer =
        ClientSocket::connect(&server.ws_endpoint(&name), &key, Some(write_password)).await?;
    writer.flush().await;

    // test write permissions
    writer.send(WsClient::Create(0, 0)).await;
    writer.flush().await;
    assert_eq!(
        writer.shells.len(),
        1,
        "Writer should be able to create a shell"
    );
    assert!(writer.errors.is_empty(), "Writer should not receive errors");

    // connect with read-only access
    let mut reader = ClientSocket::connect(&server.ws_endpoint(&name), &key, None).await?;
    reader.flush().await;

    // test read-only restrictions
    reader.send(WsClient::Create(0, 0)).await;
    reader.flush().await;
    assert!(
        !reader.errors.is_empty(),
        "Reader should receive an error when attempting to create shell"
    );
    assert_eq!(
        reader.shells.len(),
        1,
        "Reader should still see the existing shell"
    );

    Ok(())
}




/// Send `content` as an encrypted file upload, in chunks of `chunk_size` bytes.
async fn upload(s: &mut ClientSocket, key: &str, id: u32, name: &str, content: &[u8], chunk_size: usize) {
    let encrypt = Encrypt::new(key);
    let enc_base = 0x1234_5678_9abc;
    let mut pos = 0;
    loop {
        let end = (pos + chunk_size).min(content.len());
        let data = encrypt.segment(0x300000000, enc_base + pos as u64, &content[pos..end]);
        s.send(WsClient::UploadChunk(WsUploadChunk {
            id,
            name: name.into(),
            size: content.len() as u64,
            pos: pos as u64,
            enc_base,
            data: data.into(),
        }))
        .await;
        pos = end;
        if pos >= content.len() {
            break;
        }
    }
}

#[tokio::test]
async fn test_file_upload() -> Result<()> {
    let server = TestServer::new().await;

    let mut controller = Controller::new(&server.endpoint(), "", Runner::Echo, false, None, None, None, None).await?;
    let name = controller.name().to_owned();
    let key = controller.encryption_key().to_owned();
    let upload_dir = controller.upload_dir().to_owned();
    tokio::spawn(async move { controller.run().await });

    let mut s = ClientSocket::connect(&server.ws_endpoint(&name), &key, None).await?;
    s.flush().await;

    let content: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    upload(&mut s, &key, 77, "notes de réunion.txt", &content, 64 * 1024).await;
    time::sleep(Duration::from_millis(300)).await;
    s.flush().await;

    // One progress report per chunk, the last one carrying the saved path.
    assert_eq!(s.upload_statuses.len(), 5);
    let (id, received, path, error) = s.upload_statuses.last().unwrap().clone();
    assert_eq!((id, received, error.as_str()), (77, content.len() as u64, ""));
    assert_eq!(std::path::PathBuf::from(&path), upload_dir.join("notes de réunion.txt"));
    assert_eq!(tokio::fs::read(&path).await?, content);

    // An unknown upload continuation is rejected with an error.
    s.upload_statuses.clear();
    s.send(WsClient::UploadChunk(WsUploadChunk {
        id: 78,
        name: "x".into(),
        size: 10,
        pos: 5,
        enc_base: 0,
        data: vec![0; 5].into(),
    }))
    .await;
    time::sleep(Duration::from_millis(200)).await;
    s.flush().await;
    assert_eq!(s.upload_statuses.len(), 1);
    assert!(!s.upload_statuses[0].3.is_empty());

    tokio::fs::remove_dir_all(&upload_dir).await.ok();
    Ok(())
}

#[tokio::test]
async fn test_file_upload_read_only() -> Result<()> {
    let server = TestServer::new().await;

    let mut controller = Controller::new(&server.endpoint(), "", Runner::Echo, true, None, None, None, None).await?;
    let name = controller.name().to_owned();
    let key = controller.encryption_key().to_owned();
    let upload_dir = controller.upload_dir().to_owned();
    tokio::spawn(async move { controller.run().await });

    // Connect without the write password.
    let mut s = ClientSocket::connect(&server.ws_endpoint(&name), &key, None).await?;
    s.flush().await;
    upload(&mut s, &key, 5, "nope.txt", b"hello", 1024).await;
    s.flush().await;

    assert_eq!(s.upload_statuses.len(), 1);
    assert!(s.upload_statuses[0].3.contains("write access"));
    assert!(!upload_dir.join("nope.txt").exists());
    Ok(())
}

/// A CLI that does not announce the "upload" capability (older version) gets
/// no chunks: the browser is told right away instead of waiting for a timeout.
#[tokio::test]
async fn test_file_upload_old_cli() -> Result<()> {
    let server = TestServer::new().await;
    let mut grpc = server.grpc_client().await;
    let open_resp = grpc
        .open(OpenRequest {
            custom_name: None,
            origin: server.endpoint(),
            encrypted_zeros: Encrypt::new("").zeros().into(),
            name: String::new(),
            write_password_hash: None,
            restore_snapshot: None,
        })
        .await?
        .into_inner();
    let (name, token) = (open_resp.name, open_resp.token);

    // Old-style hello: "name,token,ide" without "upload".
    let (cli_tx, cli_rx) = tokio::sync::mpsc::unbounded_channel::<ClientUpdate>();
    cli_tx.send(ClientUpdate {
        client_message: Some(GrpcClientMessage::Hello(format!("{name},{token},ide"))),
    })?;
    let mut server_stream = grpc.channel(UnboundedReceiverStream::new(cli_rx)).await?.into_inner();

    let mut ws = ClientSocket::connect(&server.ws_endpoint(&name), "", None).await?;
    ws.flush().await;
    assert!(ws.ide_available, "other capability flags still parsed");

    upload(&mut ws, "", 3, "a.txt", b"abc", 1024).await;
    ws.flush().await;
    assert_eq!(ws.upload_statuses.len(), 1);
    assert!(ws.upload_statuses[0].3.contains("sshx update"));

    // Nothing was forwarded to the CLI.
    let forwarded = time::timeout(Duration::from_millis(200), async {
        while let Some(Ok(update)) = server_stream.next().await {
            if let Some(ServerMessage::FileChunk(_)) = update.server_message {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(!forwarded);
    drop(cli_tx);
    Ok(())
}
