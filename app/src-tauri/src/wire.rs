//! The connection between Claude's relay (relay.rs) and the app (socket.rs), and which process is
//! at its other end.

pub use imp::{Stream, bind, connect, peer, split};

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

    /// Listens there, in the place of whatever was.
    pub fn bind(path: &Path) -> io::Result<Listener> {
        let _ = std::fs::remove_file(path);
        let listener = Listener::bind(path)?;
        // Only this user: other accounts on the Mac cannot even connect.
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        Ok(listener)
    }

    pub fn split(s: Stream) -> (OwnedReadHalf, OwnedWriteHalf) {
        s.into_split()
    }

    /// The process at the other end, from the kernel.
    pub fn peer(s: &Stream) -> Option<Pid> {
        s.peer_cred().ok()?.pid()
    }
}

/// Claude does not reach the app on Windows yet: nothing listens, so nothing connects.
#[cfg(windows)]
mod imp {
    use std::io;
    use std::path::Path;

    use tokio::io::{ReadHalf, WriteHalf};

    use crate::system::Pid;

    pub use tokio::io::DuplexStream as Stream;

    pub struct Listener;

    impl Listener {
        pub async fn accept(&self) -> io::Result<(Stream, ())> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    pub async fn connect(_: &Path) -> io::Result<Stream> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn bind(_: &Path) -> io::Result<Listener> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn split(s: Stream) -> (ReadHalf<Stream>, WriteHalf<Stream>) {
        tokio::io::split(s)
    }

    pub fn peer(_: &Stream) -> Option<Pid> {
        None
    }
}
