// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The private local endpoint on which the running editor serves its MCP server: a Unix socket in a private
//! directory, or a Windows named pipe with a random name. Nothing listens on the network. A client proves
//! itself with the token as its first line ([`naves_core::mcp_token`]); a wrong or missing line closes the
//! connection. Neither the token nor the endpoint name is logged.

use std::io;
use std::time::Duration;

use naves_core::mcp_token::{MAX_LINE, Token};
use rmcp::ServiceExt;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::NavesMcp;
use super::host::Host;

/// How long a new connection has to send the token line.
const TOKEN_DEADLINE: Duration = Duration::from_secs(5);

/// How long a client waits for a busy pipe (Windows) before it gives up.
#[cfg(windows)]
const OPEN_DEADLINE: Duration = Duration::from_secs(10);

/// Anything a connection can be read from and written to.
pub trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Duplex for T {}

/// One accepted or opened connection.
pub type Stream = Box<dyn Duplex>;

/// The listening endpoint. On Unix it owns the private directory of the socket and removes it when dropped.
pub struct Endpoint {
    token: Token,
    name: String,
    inner: Inner,
}

#[cfg(unix)]
struct Inner {
    listener: tokio::net::UnixListener,
    /// Keeps the directory (and so the socket) until the endpoint is dropped.
    dir: tempfile::TempDir,
}

#[cfg(windows)]
struct Inner {
    /// The pipe instance that waits for the next client; none after one failed (a fresh one is made then).
    next: Option<tokio::net::windows::named_pipe::NamedPipeServer>,
}

#[cfg(unix)]
impl Endpoint {
    /// Opens a socket `mcp.sock` in a new private directory (mode 0700) under `$XDG_RUNTIME_DIR`, or the
    /// temporary directory when that is not set.
    ///
    /// # Errors
    ///
    /// The directory or the socket cannot be made.
    pub fn bind(token: Token) -> io::Result<Self> {
        use std::os::unix::fs::PermissionsExt as _;

        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let dir = tempfile::Builder::new().prefix("naves-").tempdir_in(base)?;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
        let path = dir.path().join("mcp.sock");
        let listener = tokio::net::UnixListener::bind(&path)?;
        Ok(Self {
            token,
            name: path.to_string_lossy().into_owned(),
            inner: Inner { listener, dir },
        })
    }
}

#[cfg(unix)]
impl Accept for Endpoint {
    async fn accept(&mut self) -> io::Result<Stream> {
        let (stream, _) = self.inner.listener.accept().await?;
        Ok(Box::new(stream))
    }
}

#[cfg(windows)]
impl Endpoint {
    /// Opens a named pipe `\\.\pipe\naves-mcp-<random>` that refuses remote clients.
    ///
    /// # Errors
    ///
    /// The pipe cannot be made.
    pub fn bind(token: Token) -> io::Result<Self> {
        use tokio::net::windows::named_pipe::ServerOptions;

        // 32 random hex digits: the first half of a fresh token (which is never used as one).
        let random = Token::generate().map_err(|e| io::Error::other(e.to_string()))?;
        let name = format!(
            r"\\.\pipe\naves-mcp-{}",
            random.to_hex().chars().take(32).collect::<String>()
        );
        let next = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(&name)?;
        Ok(Self {
            token,
            name,
            inner: Inner { next: Some(next) },
        })
    }
}

#[cfg(windows)]
impl Accept for Endpoint {
    async fn accept(&mut self) -> io::Result<Stream> {
        use tokio::net::windows::named_pipe::ServerOptions;

        let server = if let Some(server) = self.inner.next.take() {
            server
        } else {
            ServerOptions::new()
                .reject_remote_clients(true)
                .create(&self.name)?
        };
        // An error drops the broken instance; the next call makes a fresh one.
        server.connect().await?;
        // A new instance must wait before the connected one is handed out, or a second client finds no pipe.
        let fresh = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&self.name)?;
        self.inner.next = Some(fresh);
        Ok(Box::new(server))
    }
}

impl Endpoint {
    /// The private directory of the socket (Unix); the pipe of Windows has none.
    #[must_use]
    #[cfg_attr(
        unix,
        expect(
            clippy::unnecessary_wraps,
            reason = "the pipe of Windows has no directory"
        )
    )]
    pub fn dir(&self) -> Option<&std::path::Path> {
        #[cfg(unix)]
        {
            Some(self.inner.dir.path())
        }
        #[cfg(windows)]
        {
            None
        }
    }

    /// The name a client connects to: the socket path or the pipe name. A secret of the editor: it is not
    /// logged and not shown.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Reads the token line, one byte at a time so that nothing after the newline is consumed.
///
/// The line is the bytes before `\n` and holds at most [`MAX_LINE`] of them: `MAX_LINE` bytes and then `\n`
/// is returned, `MAX_LINE + 1` bytes without a `\n` is refused (`None`) right after that byte, without reading
/// further. End of input before the `\n` is refused too.
async fn read_line<S: AsyncRead + Unpin>(stream: &mut S) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let byte = stream.read_u8().await.ok()?;
        if byte == b'\n' {
            return Some(line);
        }
        if line.len() >= MAX_LINE {
            return None;
        }
        line.push(byte);
    }
}

async fn authenticate<S: AsyncRead + Unpin>(stream: &mut S, token: &Token) -> bool {
    match tokio::time::timeout(TOKEN_DEADLINE, read_line(stream)).await {
        Ok(Some(line)) => token.matches_line(&line),
        _ => false,
    }
}

async fn handle(mut stream: Stream, token: Token, host: Host) {
    if !authenticate(&mut stream, &token).await {
        // Dropping the stream closes it.
        return;
    }
    match NavesMcp::new(host).serve(stream).await {
        Ok(running) => {
            if let Err(e) = running.waiting().await {
                tracing::warn!("an MCP connection ended with an error: {e}");
            }
        }
        Err(e) => tracing::warn!("an MCP connection could not start: {e}"),
    }
}

/// Something that hands out connections: the endpoint, or a fake in tests.
trait Accept: Send {
    fn accept(&mut self) -> impl std::future::Future<Output = io::Result<Stream>> + Send;
}

/// The first and the longest pause after a failed accept.
const BACKOFF_FIRST: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_secs(2);

/// Serves MCP on the endpoint until the task is aborted or the runtime stops; the connections end with it. Every connection gets its own task and its own host from
/// `make_host`. An accept that fails (too many open files, a client that left in the middle) is tried again
/// after a pause that doubles up to two seconds: the listener never ends by itself.
pub async fn serve(endpoint: Endpoint, make_host: impl Fn() -> Host + Send + Sync + 'static) {
    let token = endpoint.token.clone();
    serve_on(endpoint, token, make_host).await;
}

async fn serve_on(
    mut listener: impl Accept,
    token: Token,
    make_host: impl Fn() -> Host + Send + Sync + 'static,
) {
    let mut pause = BACKOFF_FIRST;
    // the connections belong to this task: when it is aborted they end with it, as the runtime used to end them
    let mut connections = tokio::task::JoinSet::new();
    loop {
        match listener.accept().await {
            Ok(stream) => {
                pause = BACKOFF_FIRST;
                // forget the connections that have ended
                while connections.try_join_next().is_some() {}
                connections.spawn(handle(stream, token.clone(), make_host()));
            }
            Err(e) => {
                tracing::warn!("accepting an MCP connection failed, trying again: {e}");
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(BACKOFF_MAX);
            }
        }
    }
}

/// Connects to an endpoint and sends the token line.
///
/// # Errors
///
/// The endpoint cannot be reached.
pub async fn connect(name: &str, token: &Token) -> io::Result<Stream> {
    let mut stream = open(name).await?;
    let mut line = token.to_hex();
    line.push('\n');
    stream.write_all(line.as_bytes()).await?;
    stream.flush().await?;
    Ok(stream)
}

#[cfg(unix)]
async fn open(name: &str) -> io::Result<Stream> {
    Ok(Box::new(tokio::net::UnixStream::connect(name).await?))
}

#[cfg(windows)]
async fn open(name: &str) -> io::Result<Stream> {
    use tokio::net::windows::named_pipe::ClientOptions;

    /// `ERROR_PIPE_BUSY`: every instance is in use for a moment.
    const PIPE_BUSY: i32 = 231;
    let wait = async {
        loop {
            match ClientOptions::new().open(name) {
                Ok(client) => return Ok(Box::new(client) as Stream),
                Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => return Err(e),
            }
        }
    };
    tokio::time::timeout(OPEN_DEADLINE, wait)
        .await
        .unwrap_or_else(|_| {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the pipe stayed busy",
            ))
        })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use rmcp::model::CallToolRequestParams;

    use super::*;
    use crate::mcp::host::StandaloneHost;

    /// A served endpoint on a synthetic project (no DEM: `project_get` needs none).
    struct Fixture {
        _dir: tempfile::TempDir,
        name: String,
        token: Token,
        server: tokio::task::JoinHandle<()>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    fn start() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        naves_core::project::Project::new("Endpoint", 47.55, 12.975, 1500.0)
            .save(dir.path())
            .unwrap();
        let token = Token::generate().unwrap();
        let endpoint = Endpoint::bind(token.clone()).unwrap();
        let name = endpoint.name().to_owned();
        let project: std::path::PathBuf = dir.path().to_path_buf();
        let server = tokio::spawn(serve(endpoint, move || {
            Host::Standalone(Box::new(StandaloneHost::new(
                Path::new(&project),
                Arc::new(|| Err("no tools in this test".to_owned())),
            )))
        }));
        Fixture {
            _dir: dir,
            name,
            token,
            server,
        }
    }

    async fn project_name(f: &Fixture) -> String {
        let stream = connect(&f.name, &f.token).await.unwrap();
        let client = ().serve(stream).await.unwrap();
        let result = client
            .call_tool(CallToolRequestParams::new("project_get"))
            .await
            .unwrap();
        let text = result
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect::<Vec<_>>()
            .join("\n");
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value["name"].as_str().unwrap().to_owned()
    }

    /// Fails `fail` times (a kind no `ErrorKind` of its own, like EMFILE), then waits for ever.
    struct Flaky {
        attempts: Arc<std::sync::atomic::AtomicUsize>,
        fail: usize,
    }

    impl Accept for Flaky {
        async fn accept(&mut self) -> io::Result<Stream> {
            let n = self
                .attempts
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n < self.fail {
                return Err(io::Error::other("too many open files"));
            }
            std::future::pending().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_accept_error_is_retried_and_the_listener_lives() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let attempts = Arc::new(AtomicUsize::new(0));
        let flaky = Flaky {
            attempts: Arc::clone(&attempts),
            fail: 6,
        };
        let task = tokio::spawn(serve_on(flaky, Token::generate().unwrap(), || {
            Host::Standalone(Box::new(StandaloneHost::new(
                Path::new("."),
                Arc::new(|| Err("none".to_owned())),
            )))
        }));
        // the pauses are 0.1, 0.2, 0.4, 0.8, 1.6 and 2 s: 5.1 s for six errors
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            7,
            "six errors, then a wait"
        );
        assert!(!task.is_finished(), "the listener ended");
        task.abort();
    }

    #[tokio::test]
    async fn a_right_token_is_served() {
        let f = start();
        assert_eq!(project_name(&f).await, "Endpoint");
    }

    #[tokio::test]
    async fn a_wrong_token_is_closed() {
        let f = start();
        let other = Token::generate().unwrap();
        let mut stream = connect(&f.name, &other).await.unwrap();
        expect_closed_silently(&mut stream).await;
    }

    #[tokio::test]
    async fn a_silent_client_does_not_block_others() {
        let f = start();
        let mut silent = open(&f.name).await.unwrap();
        // Served at once, with the silent client still connected.
        assert_eq!(project_name(&f).await, "Endpoint");
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(6)).await;
        // the close arrives over the real socket: wait for it in real time (an idle paused clock would jump
        // past the 2 s wait before the socket event is seen when the machine is busy)
        tokio::time::resume();
        expect_closed_silently(&mut silent).await;
    }

    /// Reads until the server closes the connection; fails (instead of hanging) when it does not, or when
    /// it sends anything. Callers send nothing the server leaves unread, so the close is no reset.
    async fn expect_closed_silently(stream: &mut Stream) {
        expect_closed_silently_within(stream, Duration::from_secs(2)).await;
    }

    /// [`expect_closed_silently`], with a wait of `wait`.
    async fn expect_closed_silently_within(stream: &mut Stream, wait: Duration) {
        let mut buf = Vec::new();
        let n = tokio::time::timeout(wait, stream.read_to_end(&mut buf))
            .await
            .expect("the server did not close the connection");
        n.unwrap();
        assert!(buf.is_empty(), "the server sent bytes");
    }

    #[tokio::test]
    async fn more_than_the_cap_without_a_newline_is_closed() {
        let f = start();
        let mut stream = open(&f.name).await.unwrap();
        stream.write_all(&[b'a'; MAX_LINE + 1]).await.unwrap();
        expect_closed_silently(&mut stream).await;
    }

    #[tokio::test]
    async fn bytes_without_a_newline_then_a_close_are_refused() {
        let f = start();
        let mut stream = open(&f.name).await.unwrap();
        stream
            .write_all(&f.token.to_hex().into_bytes())
            .await
            .unwrap();
        stream.shutdown().await.unwrap();
        if cfg!(windows) {
            // a named pipe cannot be half-closed: `shutdown` does not end the server's input there, so the server
            // ends the connection when the token deadline runs out instead
            expect_closed_silently_within(&mut stream, TOKEN_DEADLINE + Duration::from_secs(2))
                .await;
        } else {
            expect_closed_silently(&mut stream).await;
        }
    }

    /// A reader with `bytes`, then end of input.
    fn input(bytes: &[u8]) -> std::io::Cursor<Vec<u8>> {
        std::io::Cursor::new(bytes.to_vec())
    }

    #[tokio::test]
    async fn the_longest_line_is_read_and_one_more_byte_is_refused() {
        let mut ok = vec![b'a'; MAX_LINE];
        ok.push(b'\n');
        assert_eq!(read_line(&mut input(&ok)).await, Some(vec![b'a'; MAX_LINE]));
        let mut too_long = vec![b'a'; MAX_LINE + 1];
        too_long.push(b'\n');
        assert_eq!(read_line(&mut input(&too_long)).await, None);
    }

    #[tokio::test]
    async fn a_refused_line_is_not_read_further() {
        let mut data = vec![b'a'; MAX_LINE + 1];
        data.extend_from_slice(b"tail");
        let mut reader = input(&data);
        assert_eq!(read_line(&mut reader).await, None);
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, b"tail");
    }

    #[tokio::test]
    async fn nothing_after_the_newline_is_consumed() {
        let mut reader = input(b"abc\nrest");
        assert_eq!(read_line(&mut reader).await, Some(b"abc".to_vec()));
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, b"rest");
    }

    #[tokio::test]
    async fn authenticate_wants_the_token_and_a_newline() {
        let token = Token::from_hex(&"ab".repeat(32)).unwrap();
        let hex = token.to_hex().into_bytes();
        let mut with_newline = hex.clone();
        with_newline.push(b'\n');
        assert!(authenticate(&mut input(&with_newline), &token).await);
        // End of input in place of the newline.
        assert!(!authenticate(&mut input(&hex), &token).await);
        assert!(!authenticate(&mut input(b"\n"), &token).await);
        assert!(!authenticate(&mut input(b""), &token).await);
    }

    #[tokio::test]
    async fn authenticate_refuses_a_stalled_reader() {
        let token = Token::from_hex(&"ab".repeat(32)).unwrap();
        let (mut client, mut server) = tokio::io::duplex(64);
        client
            .write_all(&token.to_hex().into_bytes())
            .await
            .unwrap();
        tokio::time::pause();
        let check = tokio::spawn(async move { authenticate(&mut server, &token).await });
        tokio::time::advance(Duration::from_secs(6)).await;
        assert!(!check.await.unwrap());
        drop(client);
    }

    #[tokio::test]
    async fn two_clients_at_once() {
        let f = start();
        let (a, b) = tokio::join!(project_name(&f), project_name(&f));
        assert_eq!((a.as_str(), b.as_str()), ("Endpoint", "Endpoint"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_socket_directory_is_private() {
        use std::os::unix::fs::PermissionsExt as _;

        let f = start();
        let parent = Path::new(&f.name).parent().unwrap();
        let mode = std::fs::metadata(parent).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_directory_goes_with_the_endpoint() {
        let endpoint = Endpoint::bind(Token::generate().unwrap()).unwrap();
        let parent = Path::new(endpoint.name()).parent().unwrap().to_path_buf();
        assert!(parent.is_dir());
        drop(endpoint);
        assert!(!parent.exists());
    }
}
