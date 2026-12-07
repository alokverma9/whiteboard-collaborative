//! Inkroom HTTP/WebSocket server library modules.
//!
//! Exposed as a library crate so integration tests can assemble routers and
//! verify hardening layers, error shapes, metrics, and graceful shutdown.

#![forbid(unsafe_code)]

pub mod auth;
pub mod config;
pub mod error;
pub mod http;
pub mod server;
pub mod telemetry;
