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
                _ = async { up.await; no_more_calls().await } => {}
            }
            eprintln!("myDive mcp: the myDive app closed the connection");
            return Ok(());
        }
        let exe = std::env::current_exe().unwrap_or_default();
        if system::is_the_app(&exe.to_string_lossy()) {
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
    match wire::connect(&path).await {
        Ok(s) if socket::is_me(&s) => return Some(s),
        Ok(_) => eprintln!(
            "myDive mcp: something other than this myDive answers on {}",
            path.display()
        ),
        // Opening the app would not help: one is open, or its name is taken.
        Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied => {
            eprintln!(
                "myDive mcp: the myDive that is open and this program do not have the same rights: run both as the same user, neither as administrator"
            );
            return None;
        }
        Err(_) => {}
    }
    system::open_app(&socket::me())?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Ok(s) = wire::connect(&path).await
            && socket::is_me(&s)
        {
            return Some(s);
        }
    }
    None
}

/// Claude has closed its end. The socket has told the app, which answers what is left and closes.
/// A pipe cannot be closed by half: the answers get a moment, and the end of this process tells it.
async fn no_more_calls() {
    if cfg!(windows) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    } else {
        std::future::pending::<()>().await;
    }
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
        Arc::new(system::DialogConfirmer::default()),
        socket::config(&settings),
    )?;
    server.serve_stdio().await
}
