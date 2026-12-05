// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A scripted ACP agent for the tests of the agent client. The first argument is the script:
//!
//! - none or `normal`: answers `initialize` and `session/new`, reports the folder and the MCP servers it got on
//!   standard error, and ends when its standard input closes;
//! - `ignore-stdin-close`: the same, but stays alive when its standard input closes;
//! - `with-grandchild FILE`: the same as `ignore-stdin-close`, and it starts a program that outlives it (Unix only:
//!   `sleep`) and writes that program's process id to `FILE`;
//! - `hang-on-init` and `hang-on-session`: never answer `initialize` or `session/new`;
//! - `exit-after-init N`: writes `oops` to standard error and exits with code N on `initialize`;
//! - `exit-at-start`: writes what a program says about a bad argument to standard error and exits with code 2
//!   before it reads a line.

use std::io::{self, Write};

use agent_client_protocol::{Agent, Lines, v1::schema as v1};
use futures::{SinkExt, StreamExt};
use tokio_util::codec::{FramedRead, FramedWrite, LinesCodec};

/// A line on standard error; the test reads it back. A failed write only loses the line.
fn report(line: &str) {
    if writeln!(io::stderr(), "{line}").is_err() {
        std::process::exit(2);
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let script = args.next().unwrap_or_else(|| "normal".to_owned());
    let second = args.next();
    let code: i32 = second.as_deref().and_then(|n| n.parse().ok()).unwrap_or(1);
    if script == "exit-at-start" {
        // what a program prints for an argument it does not know, before it speaks the protocol at all
        report("usage: fake [-h]");
        report("fake: error: unrecognized arguments");
        std::process::exit(2);
    }
    if script == "with-grandchild" {
        let file = second.ok_or("with-grandchild needs a file")?;
        let grandchild = std::process::Command::new("sleep")
            .arg("600")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        std::fs::write(file, grandchild.id().to_string())?;
    }

    let sink = SinkExt::<String>::sink_map_err(
        FramedWrite::new(tokio::io::stdout(), LinesCodec::new()),
        |e| io::Error::other(e.to_string()),
    );
    let stream = FramedRead::new(tokio::io::stdin(), LinesCodec::new())
        .map(|line| line.map_err(|e| io::Error::other(e.to_string())));

    let exit_on_init = script == "exit-after-init";
    let hang_on_init = script == "hang-on-init";
    let hang_on_session = script == "hang-on-session";
    let result = Agent
        .v1()
        .on_receive_request(
            async move |initialize: v1::InitializeRequest, responder, _cx| {
                if exit_on_init {
                    report("oops");
                    std::process::exit(code);
                }
                if hang_on_init {
                    std::future::pending::<()>().await;
                }
                responder.respond(
                    v1::InitializeResponse::new(initialize.protocol_version)
                        .agent_info(v1::Implementation::new("fake-acp-agent", "1.2.3")),
                )
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |new: v1::NewSessionRequest, responder, _cx| {
                if hang_on_session {
                    std::future::pending::<()>().await;
                }
                let servers = serde_json::to_string(&new.mcp_servers)?;
                report(&format!("session cwd={} mcp={servers}", new.cwd.display()));
                responder.respond(v1::NewSessionResponse::new("s1"))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_to(Lines::new(sink, stream))
        .await;
    if script == "ignore-stdin-close" || script == "with-grandchild" {
        // the test ends this process by killing it
        std::future::pending::<()>().await;
    }
    Ok(result?)
}
