//! The read-only MCP server, `horarium mcp` (ADR-0017): tools on the command
//! layer, spoken over the standard streams to the client that launched it.
//!
//! It reads the database as the CLI does (ADR-0015), once per call, and writes
//! one thing: a line per call that reaches a tool, in the audit file. It opens no socket and has no
//! tool that changes anything. Every window-derived text of a result sits under
//! an `untrusted` key, cleaned and cut by the command layer; the server never
//! builds a sentence from it (I8).
//!
//! The standard output belongs to the protocol: nothing else may print to it.

mod server;

use std::io::{self, Write as _};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use horarium_model::Timestamp;
use rmcp::ServiceExt as _;
use tokio::io::{AsyncRead, AsyncWrite};

pub use server::{INSTRUCTIONS, NOTICE};

/// How the server finds its data and the time.
#[derive(Clone)]
pub struct Config {
    /// The database to read.
    pub database: PathBuf,
    /// The time of a call, in the zone whose dates the tools talk about. It is
    /// read at every call, because the server lives as long as the client.
    pub clock: Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

/// The server could not start, or stopped with an error.
#[derive(Debug)]
pub struct ServeError(String);

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ServeError {}

/// The standard output, written and flushed at once on the calling thread.
/// Tokio's own `Stdout` hands writes to a blocking thread and in this setup
/// (a runtime on one thread) the reply never reached the pipe.
///
/// The blocking write is intended. All tool work is synchronous on that
/// current-thread runtime, so nothing else could run during the write anyway,
/// and a stalled stdout pipe back-pressures the whole server: it stops
/// answering until the client reads again.
struct StdoutNow;

impl AsyncWrite for StdoutNow {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(io::stdout().lock().write(buf))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(io::stdout().lock().flush())
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll_flush(cx)
    }
}

/// Serves one client over `reader` and `writer` until it closes the input.
///
/// # Errors
///
/// [`ServeError`] if the handshake or the connection fails.
pub async fn serve<R, W>(config: Config, reader: R, writer: W) -> Result<(), ServeError>
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let running = server::Horarium::new(config)
        .serve((reader, writer))
        .await
        .map_err(|error| ServeError(format!("cannot start the MCP server: {error}")))?;
    running
        .waiting()
        .await
        .map(drop)
        .map_err(|error| ServeError(format!("the MCP server stopped: {error}")))
}

/// Serves the client on the standard input and output, on a runtime of its own,
/// and returns when the client closes the input.
///
/// # Errors
///
/// [`ServeError`], or the runtime could not be built.
pub fn run_stdio(config: Config) -> Result<(), ServeError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|error: io::Error| ServeError(format!("cannot start a runtime: {error}")))?;
    let result = runtime.block_on(serve(config, tokio::io::stdin(), StdoutNow));
    // A read of the standard input cannot be cancelled; do not wait for one.
    runtime.shutdown_timeout(Duration::from_millis(200));
    result
}
