// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The line transport to the agent. The agent is untrusted, so a line is capped: the SDK's own
//! `ByteStreams` and `Lines` read a line of any length into memory.

use std::io;

use agent_client_protocol::Lines;
use futures::{Sink, SinkExt, Stream, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::codec::{FramedRead, FramedWrite, LinesCodec, LinesCodecError};

/// The longest line read from the agent, in bytes.
pub(crate) const MAX_LINE: usize = 16 * 1024 * 1024;

/// The sink and the stream of [`lines`].
fn parts(
    read: impl AsyncRead + Send + Unpin + 'static,
    write: impl AsyncWrite + Send + Unpin + 'static,
) -> (
    impl Sink<String, Error = io::Error>,
    impl Stream<Item = io::Result<String>>,
) {
    let sink =
        SinkExt::<String>::sink_map_err(FramedWrite::new(write, LinesCodec::new()), codec_error);
    let stream = FramedRead::new(read, LinesCodec::new_with_max_length(MAX_LINE))
        .filter(|line| std::future::ready(!matches!(line, Ok(text) if text.trim().is_empty())))
        .map(|line| line.map_err(codec_error).and_then(json_line));
    (sink, stream)
}

/// A codec error as an `io::Error`; a line over the cap says so in words the user can read.
fn codec_error(error: LinesCodecError) -> io::Error {
    match error {
        LinesCodecError::MaxLineLengthExceeded => io::Error::new(
            io::ErrorKind::InvalidData,
            "The agent sent a message larger than 16 MiB",
        ),
        LinesCodecError::Io(error) => error,
    }
}

/// A line that is JSON, or an error. The SDK answers a line it cannot parse and goes on, so an agent that writes
/// garbage would never end the session; checking here (without building a value) ends it.
fn json_line(line: String) -> io::Result<String> {
    serde_json::from_str::<serde::de::IgnoredAny>(&line).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "The agent sent something that is not JSON",
        )
    })?;
    Ok(line)
}

/// A line transport over `read` and `write` that ends with an error on a line over [`MAX_LINE`].
pub(crate) fn lines(
    read: impl AsyncRead + Send + Unpin + 'static,
    write: impl AsyncWrite + Send + Unpin + 'static,
) -> Lines<impl Sink<String, Error = io::Error>, impl Stream<Item = io::Result<String>>> {
    let (sink, stream) = parts(read, write);
    Lines::new(sink, stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol::{Agent, Client, schema::ProtocolVersion, v1::schema as v1};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn a_line_round_trips() {
        let (ours, mut theirs) = tokio::io::duplex(1024);
        let (read, write) = tokio::io::split(ours);
        let (mut sink, mut stream) = parts(read, write);
        theirs.write_all(b"1\n").await.unwrap();
        assert_eq!(stream.next().await.unwrap().unwrap(), "1");
        sink.send("y".to_owned()).await.unwrap();
        let mut got = [0u8; 2];
        theirs.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"y\n");
    }

    #[tokio::test]
    async fn a_line_that_is_not_json_is_an_error() {
        let (ours, mut theirs) = tokio::io::duplex(1024);
        let (read, write) = tokio::io::split(ours);
        let (_sink, mut stream) = parts(read, write);
        theirs.write_all(b"{\"a\": 1}\nnot json\n").await.unwrap();
        assert_eq!(stream.next().await.unwrap().unwrap(), "{\"a\": 1}");
        let error = stream.next().await.unwrap().unwrap_err();
        assert_eq!(
            error.to_string(),
            "The agent sent something that is not JSON"
        );
    }

    #[tokio::test]
    async fn blank_lines_are_skipped() {
        let (ours, mut theirs) = tokio::io::duplex(1024);
        let (read, write) = tokio::io::split(ours);
        let (_sink, mut stream) = parts(read, write);
        theirs.write_all(b"\n\r\n   \n1\n").await.unwrap();
        assert_eq!(stream.next().await.unwrap().unwrap(), "1");
    }

    #[tokio::test]
    async fn a_line_over_the_cap_is_an_error() {
        let (ours, mut theirs) = tokio::io::duplex(64 * 1024);
        let (read, write) = tokio::io::split(ours);
        let (_sink, mut stream) = parts(read, write);
        let writer = tokio::spawn(async move {
            let chunk = vec![b'a'; 64 * 1024];
            for _ in 0..=(MAX_LINE / chunk.len()) {
                // The reader stops at the cap; a broken pipe after that is expected.
                if theirs.write_all(&chunk).await.is_err() {
                    break;
                }
            }
            theirs
        });
        let error = stream.next().await.unwrap().unwrap_err();
        assert_eq!(
            error.to_string(),
            "The agent sent a message larger than 16 MiB"
        );
        drop(stream);
        // the writer task only writes; it ends with the stream or on the broken pipe
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn a_handshake_against_an_in_process_agent() {
        let (client_end, agent_end) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_end);
        let (ar, aw) = tokio::io::split(agent_end);
        let agent = tokio::spawn(
            Agent
                .v1()
                .on_receive_request(
                    async |initialize: v1::InitializeRequest, responder, _cx| {
                        responder.respond(v1::InitializeResponse::new(initialize.protocol_version))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .connect_to(lines(ar, aw)),
        );
        let version = Client
            .v1()
            .connect_with(lines(cr, cw), async |cx| {
                let response = cx
                    .send_request(v1::InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await?;
                Ok(response.protocol_version)
            })
            .await
            .unwrap();
        assert_eq!(version, ProtocolVersion::V1);
        agent.abort();
    }
}
