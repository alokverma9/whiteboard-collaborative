//! Inkroom HTTP/WebSocket server library modules.
//!
//! Exposed as a library crate so integration tests can assemble routers and
//! verify hardening layers, error shapes, metrics, and graceful shutdown.

#![forbid(unsafe_code)]

pub mod account;
pub mod auth;
pub mod authz;
pub mod billing;
pub mod boards;
pub mod config;
pub mod error;
pub mod exports;
pub mod http;
pub mod members;
pub mod persistence;
pub mod server;
pub mod share_links;
pub mod telemetry;
pub mod validation;
pub mod versions;
pub mod workspaces;
pub mod ws_gateway;
pub mod ws_tickets;
