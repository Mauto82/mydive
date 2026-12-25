//! `mydive-app mcp`, what Claude starts (drivers.rs registers it): a relay between Claude's stdio
//! and the running app's socket (socket.rs).

use std::sync::Arc;
use std::time::Duration;

use mydive_core::Platform;
use mydive_store::Store;
use tokio::io::AsyncWriteExt;

use crate::system::{self, Desktop, permissions};
use crate::{socket, wire};

/// Through the app, so its permissions, HUD and kill switch apply; it is opened when it is not
/// running. Only a development build outside a bundle serves itself when no app answers: the
/// bundle's binary never does, or anything able to start it as its own process (open, a launch
/// agent) would get myDive.app's permissions with no question.
pub fn serve_mcp() -> anyhow::Result<()> {
    if cfg!(windows) {
        anyhow::bail!("Claude does not reach the myDive app on Windows yet: use mydive mcp");
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let out = rt.block_on(async {
        if let Some(stream) = reach_app().await {
            let (mut from_app, mut to_app) = wire::split(stream);
            let up = async {
                let _ = tokio::io::copy(&mut tokio::io::stdin(), &mut to_app).await;
                let _ = to_app.shutdown().await;
            };
            let down = async {
                let _ = tokio::io::copy(&mut from_app, &mut tokio::io::stdout()).await;
            };
            // Done when the app closes (the client was not allowed, or the app quit).
            tokio::select! {
                _ = down => {}
                _ = async { up.await; std::future::pending::<()>().await } => {}
            }
            eprintln!("myDive mcp: the myDive app closed the connection");
            return Ok(());
        }
        let exe = std::env::current_exe().unwrap_or_default();
        if exe.to_string_lossy().contains(".app/") {
            anyhow::bail!("myDive mcp: the myDive app did not answer; open myDive and try again");
        }
        eprintln!("myDive mcp: no myDive app (development build); serving from this process");
        serve_here().await
    });
    // The read of stdin never returns while Claude keeps the pipe open: do not wait for it.
    rt.shutdown_background();
    out
}

/// A connection to the app's socket, opening the app first if it is not running. Only this
/// same app answers: something else on the socket would see Claude's calls and could answer with
/// made-up screens.
async fn reach_app() -> Option<wire::Stream> {
    let path = socket::path()?;
    let me = socket::me();
    let ours = |s: &wire::Stream| socket::peer_exe(s).is_some_and(|e| e == me);
    if let Ok(s) = wire::connect(&path).await {
        if ours(&s) {
            return Some(s);
        }
        eprintln!(
            "myDive mcp: something other than this myDive answers on {}",
            path.display()
        );
    }
    let bundle = &me[..me.find(".app/")? + 4];
    std::process::Command::new("/usr/bin/open")
        .args(["-g", bundle])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .ok()?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Ok(s) = wire::connect(&path).await
            && ours(&s)
        {
            return Some(s);
        }
    }
    None
}

async fn serve_here() -> anyhow::Result<()> {
    let perms = permissions();
    if !perms.accessibility || !perms.screen_recording {
        eprintln!(
            "myDive mcp: missing permissions (accessibility: {}, screen recording: {}) for the app that starts this server",
            perms.accessibility, perms.screen_recording
        );
    }
    let settings = mydive_store::app_db_path()
        .filter(|p| p.exists())
        .and_then(|p| Store::open(&p).ok())
        .and_then(|st| st.settings().ok())
        .unwrap_or_default();
    let platform: Arc<dyn Platform> = Arc::new(Desktop::new().hiding(&settings.hidden_apps));
    let server = mydive_mcp::MydiveServer::new(
        platform,
        Arc::new(system::DialogConfirmer),
        socket::config(&settings),
    )?;
    server.serve_stdio().await
}
