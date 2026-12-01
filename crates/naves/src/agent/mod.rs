// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The agent chat: an ACP client that talks to a coding agent run as a child process.

pub(crate) mod client;
pub(crate) mod events;
pub(crate) mod presets;
pub(crate) mod process;
pub(crate) mod register;
pub(crate) mod transport;
