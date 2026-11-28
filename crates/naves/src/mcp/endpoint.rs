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
    _dir: tempfile::TempDir,
}

#[cfg(windows)]
struct Inner {
    /// The pipe instance that waits for the next client.
    next: tokio::net::windows::named_pipe::NamedPipeServer,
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
            inner: Inner {
                listener,
                _dir: dir,
            },
        })
    }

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
            inner: Inner { next },
        })
    }

    async fn accept(&mut self) -> io::Result<Stream> {
        use tokio::net::windows::named_pipe::ServerOptions;

        self.inner.next.connect().await?;
        // A new instance must wait before the connected one is handed out, or a second client finds no pipe.
        let fresh = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&self.name)?;
        Ok(Box::new(std::mem::replace(&mut self.inner.next, fresh)))
    }
}

impl Endpoint {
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

/// Serves MCP on the endpoint until the runtime stops or the listener fails for good. Every connection
/// gets its own task and its own host from `make_host`.
pub async fn serve(mut endpoint: Endpoint, make_host: impl Fn() -> Host + Send + Sync + 'static) {
    loop {
        match endpoint.accept().await {
            Ok(stream) => {
                tokio::spawn(handle(stream, endpoint.token.clone(), make_host()));
            }
            Err(e) if is_transient(&e) => tracing::warn!("accepting an MCP connection failed: {e}"),
            Err(e) => {
                tracing::warn!("the MCP endpoint stopped: {e}");
                return;
            }
        }
    }
}

/// Errors of one connection attempt that do not end the listener.
fn is_transient(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::Interrupted
            | io::ErrorKind::WouldBlock
            | io::ErrorKind::TimedOut
    )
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
    loop {
        match ClientOptions::new().open(name) {
            Ok(client) => return Ok(Box::new(client)),
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => return Err(e),
        }
    }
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
        let mut buf = Vec::new();
        let n = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut buf))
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
        expect_closed_silently(&mut stream).await;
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
