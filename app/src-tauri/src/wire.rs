//! The connection between Claude's relay (relay.rs) and the app (socket.rs), and which process is
//! at its other end.

pub use imp::{AGAIN, Stream, accept, bind, connect, peer, split};

#[cfg(unix)]
mod imp {
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

    use crate::system::Pid;

    pub use tokio::net::{UnixListener as Listener, UnixStream as Stream};

    pub async fn connect(path: &Path) -> io::Result<Stream> {
        Stream::connect(path).await
    }

    /// Whatever has the socket is replaced: a failure would come back.
    pub const AGAIN: Option<std::time::Duration> = None;

    /// Listens there, in the place of whatever was.
    pub fn bind(path: &Path) -> io::Result<Listener> {
        let _ = std::fs::remove_file(path);
        let listener = Listener::bind(path)?;
        // Only this user: other accounts on the Mac cannot even connect.
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        Ok(listener)
    }

    pub async fn accept(listener: &mut Listener) -> io::Result<Stream> {
        listener.accept().await.map(|(stream, _)| stream)
    }

    pub fn split(s: Stream) -> (OwnedReadHalf, OwnedWriteHalf) {
        s.into_split()
    }

    /// The process at the other end, from the kernel.
    pub fn peer(s: &Stream) -> Option<Pid> {
        s.peer_cred().ok()?.pid()
    }
}

/// A named pipe: only this user's programs, on this computer, can open it.
#[cfg(windows)]
mod imp {
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::time::Duration;

    use mydive_windows::{PipeAccess, pipe_client, pipe_is_mine, pipe_server};
    use tokio::io::{AsyncRead, AsyncWrite};
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    use crate::system::Pid;

    /// The app's end or the relay's.
    pub enum Stream {
        App(NamedPipeServer),
        Relay(NamedPipeClient),
    }

    type Reader = Box<dyn AsyncRead + Send + Unpin>;
    type Writer = Box<dyn AsyncWrite + Send + Unpin>;

    pub struct Listener {
        name: std::path::PathBuf,
        access: PipeAccess,
        /// The end the next program opens: one is always there, or it would find no pipe.
        next: NamedPipeServer,
    }

    fn end(name: &Path, access: &PipeAccess, first: bool) -> io::Result<NamedPipeServer> {
        let mut options = ServerOptions::new();
        options
            .first_pipe_instance(first)
            .reject_remote_clients(true);
        // SAFETY: with() gives a SECURITY_ATTRIBUTES that lives for the call.
        access.with(|attrs| unsafe { options.create_with_security_attributes_raw(name, attrs) })
    }

    /// ERROR_PIPE_BUSY: another program has just taken the end that was there.
    const BUSY: i32 = 231;

    /// PermissionDenied when the pipe is of another user, or when this program and the one that
    /// made it are not trusted as much: one of them runs as administrator.
    pub async fn connect(path: &Path) -> io::Result<Stream> {
        for _ in 0..40 {
            match ClientOptions::new().open(path) {
                Err(e) if e.raw_os_error() == Some(BUSY) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Ok(pipe) if !pipe_is_mine(pipe.as_raw_handle()) => {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                other => return other.map(Stream::Relay),
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    /// How long after a failure to listen again: whoever has the name may leave it.
    pub const AGAIN: Option<Duration> = Some(Duration::from_secs(5));

    /// Fails when there is a pipe of that name already: it cannot be replaced, nor shared.
    pub fn bind(path: &Path) -> io::Result<Listener> {
        let access = PipeAccess::mine()?;
        Ok(Listener {
            next: end(path, &access, true)?,
            name: path.into(),
            access,
        })
    }

    pub async fn accept(listener: &mut Listener) -> io::Result<Stream> {
        loop {
            let opened = listener.next.connect().await;
            let next = end(&listener.name, &listener.access, false)?;
            let this = std::mem::replace(&mut listener.next, next);
            // One that opened the pipe and left at once is an error: the next one's turn.
            if opened.is_ok() {
                return Ok(Stream::App(this));
            }
        }
    }

    pub fn split(s: Stream) -> (Reader, Writer) {
        match s {
            Stream::App(s) => {
                let (r, w) = tokio::io::split(s);
                (Box::new(r), Box::new(w))
            }
            Stream::Relay(s) => {
                let (r, w) = tokio::io::split(s);
                (Box::new(r), Box::new(w))
            }
        }
    }

    /// The process at the other end, from the kernel; none when it is another user's.
    pub fn peer(s: &Stream) -> Option<Pid> {
        match s {
            Stream::App(s) => pipe_client(s.as_raw_handle()),
            Stream::Relay(s) => pipe_server(s.as_raw_handle()),
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::path::PathBuf;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    fn name(what: &str) -> PathBuf {
        PathBuf::from(format!(
            r"\\.\pipe\mydive-test-{what}-{}",
            std::process::id()
        ))
    }

    #[test]
    fn words_go_both_ways_and_each_end_knows_the_other() {
        tauri::async_runtime::block_on(async {
            let path = name("words");
            let mut listener = bind(&path).unwrap();
            for n in 0..3u8 {
                let relay = connect(&path).await.unwrap();
                let app = accept(&mut listener).await.unwrap();
                let me = Some(std::process::id());
                assert_eq!((peer(&relay), peer(&app)), (me, me));
                let ((mut from_relay, mut to_relay), (mut from_app, mut to_app)) =
                    (split(app), split(relay));
                to_app.write_all(&[n, 1]).await.unwrap();
                to_relay.write_all(&[n, 2]).await.unwrap();
                let mut buf = [0; 2];
                from_relay.read_exact(&mut buf).await.unwrap();
                assert_eq!(buf, [n, 1]);
                from_app.read_exact(&mut buf).await.unwrap();
                assert_eq!(buf, [n, 2]);
                // The relay ends: the app reads the end, or that the pipe is broken.
                drop((from_app, to_app));
                assert_eq!(from_relay.read(&mut buf).await.unwrap_or(0), 0);
            }
        });
    }

    #[test]
    fn a_program_that_leaves_at_once_does_not_stop_the_others() {
        tauri::async_runtime::block_on(async {
            let path = name("leaves");
            let mut listener = bind(&path).unwrap();
            drop(connect(&path).await.unwrap());
            let next = tokio::spawn({
                let path = path.clone();
                async move { connect(&path).await }
            });
            // The first may still count as connected: its end comes at the first read.
            let serving = async {
                loop {
                    accept(&mut listener).await.unwrap();
                }
            };
            tokio::select! {
                () = serving => {}
                relay = next => assert!(relay.unwrap().is_ok()),
            }
        });
    }

    #[test]
    fn the_name_is_taken_once() {
        tauri::async_runtime::block_on(async {
            let path = name("once");
            let first = bind(&path).unwrap();
            assert!(bind(&path).is_err());
            drop(first);
            assert!(bind(&path).is_ok());
            assert!(connect(&name("nobody")).await.is_err());
        });
    }
}
