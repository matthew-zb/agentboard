//! Remote access (remote spec): a browser on this PC and the SSH tunnel (plan 261204; Tailscale
//! was removed, plan 261207). A separate 127.0.0.1 listener and axum router, started only when
//! the user turns it on — never mixed with `control.rs`.
pub mod settings;
pub mod auth;
pub mod frames;
pub mod hub;
pub mod inputlog;
pub mod rpc;
pub mod upload;
pub mod server;
pub mod slack;
pub mod tunnel;
pub mod ws;
