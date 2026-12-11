//! Anydeck keypad Unix domain socket bridge (SPEC-05).
//!
//! Each open `zed-kot` window exposes a user-only (`0600`) Unix socket under
//! `~/.zed-kot/bridge/<pid>-<entity>.sock` speaking Protocol v1 line-delimited
//! JSON RPC (`state`, `run`, `recent`, `open`).

pub mod protocol;
mod server;

use gpui::{App, actions};

pub use protocol::{
    BridgeAction, BridgeRequest, BridgeResponse, PROTOCOL_VERSION, WindowStatePayload,
};
pub use server::BridgeGlobalState;

actions!(
    kot_anydeck,
    [
        /// Installs or updates the bundled zed-kot extension for Anydeck.
        InstallAnydeckExtension,
        /// Enables or disables the local Anydeck Unix socket bridge.
        ToggleBridge,
    ]
);

pub fn init(cx: &mut App) {
    server::init(cx);
}
