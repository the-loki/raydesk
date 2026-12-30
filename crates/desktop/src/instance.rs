//! Only one program runs per user and configuration. Starting it again shows the window of the
//! one that runs already.

use crate::tray::Request;
use anyhow::{Context, Result};
use std::{
    fs::{self, File, TryLockError},
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::mpsc::UnboundedSender,
    time::timeout,
};

/// Makes this the running program, or asks the one that already runs to `open` its window.
/// Returns whether this program should go on.
pub(crate) fn claim(dir: &Path, open: bool, requests: UnboundedSender<Request>) -> Result<bool> {
    fs::create_dir_all(dir)?;
    let lock = File::create(dir.join("raydesk.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            if open {
                ask_to_open(dir)?;
            }
            return Ok(false);
        }
        Err(TryLockError::Error(e)) => {
            return Err(e).context(t!("error.config.lock"));
        }
    }
    let mut callers = platform::Callers::new(dir)?;
    tokio::spawn(async move {
        // The system unlocks the file when this program ends, in whatever way that happens.
        let _lock = lock;
        while let Ok(caller) = callers.next().await {
            if is_request(caller).await && requests.send(Request::Open).is_err() {
                break;
            }
        }
    });
    Ok(true)
}

/// Only the user who runs the program can write, so a byte tells them from any other visitor.
async fn is_request(mut caller: impl AsyncRead + Unpin) -> bool {
    let read = timeout(Duration::from_secs(1), caller.read_u8()).await;
    matches!(read, Ok(Ok(_)))
}

fn ask_to_open(dir: &Path) -> Result<()> {
    let started = Instant::now();
    loop {
        match platform::call(dir).and_then(|mut running| running.write_all(b"\n")) {
            Ok(()) => return Ok(()),
            // The other program may have been started just before this one.
            Err(_) if started.elapsed() < Duration::from_secs(3) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                return Err(e).context(t!("error.config.not_answering"));
            }
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::net::UnixStream;
    use tokio::net::UnixListener;

    const SOCKET: &str = "raydesk.sock";

    pub(super) struct Callers(UnixListener);

    impl Callers {
        pub(super) fn new(dir: &Path) -> io::Result<Self> {
            let path = dir.join(SOCKET);
            // Left behind by a program that has ended, because this one holds the lock.
            match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => UnixListener::bind(path).map(Self),
            }
        }

        pub(super) async fn next(&mut self) -> io::Result<tokio::net::UnixStream> {
            Ok(self.0.accept().await?.0)
        }
    }

    pub(super) fn call(dir: &Path) -> io::Result<impl Write> {
        UnixStream::connect(dir.join(SOCKET))
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        fs::OpenOptions,
        hash::{DefaultHasher, Hash, Hasher},
        mem,
    };
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

    fn name(dir: &Path) -> String {
        let mut hasher = DefaultHasher::new();
        dir.hash(&mut hasher);
        format!(r"\\.\pipe\raydesk-{:016x}", hasher.finish())
    }

    pub(super) struct Callers {
        name: String,
        next: NamedPipeServer,
    }

    impl Callers {
        pub(super) fn new(dir: &Path) -> io::Result<Self> {
            let name = name(dir);
            let next = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&name)?;
            Ok(Self { name, next })
        }

        pub(super) async fn next(&mut self) -> io::Result<NamedPipeServer> {
            self.next.connect().await?;
            Ok(mem::replace(
                &mut self.next,
                ServerOptions::new().create(&self.name)?,
            ))
        }
    }

    pub(super) fn call(dir: &Path) -> io::Result<impl Write> {
        OpenOptions::new().read(true).write(true).open(name(dir))
    }
}

#[cfg(test)]
mod tests {
    use super::{Request, claim};
    use tokio::sync::mpsc::unbounded_channel;

    #[tokio::test]
    async fn a_second_start_only_asks_the_first_one_to_open_its_window() {
        let dir = std::env::temp_dir().join(format!("raydesk-instance-{}", std::process::id()));
        let (first, mut asked) = unbounded_channel();
        let (second, _) = unbounded_channel();
        assert!(claim(&dir, true, first).unwrap());

        let start = |open| {
            let (dir, second) = (dir.clone(), second.clone());
            tokio::task::spawn_blocking(move || claim(&dir, open, second).unwrap())
        };
        assert!(!start(false).await.unwrap());
        assert!(!start(true).await.unwrap());
        assert_eq!(asked.recv().await, Some(Request::Open));
        assert!(
            asked.try_recv().is_err(),
            "a start in the tray opens nothing"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
