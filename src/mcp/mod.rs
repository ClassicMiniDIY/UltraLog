//! MCP (Model Context Protocol) server module for UltraLog
//!
//! This module implements an MCP server that allows MCP clients (Claude,
//! Google Antigravity, and others) to interact with the UltraLog application,
//! controlling channel visualization, computing derived channels, and analyzing
//! ECU log data.
//!
//! The server runs as a Streamable HTTP service on localhost:
//! `http://localhost:52453/mcp` (`DEFAULT_MCP_PORT`)

pub mod client;
pub mod server;

pub use server::{DEFAULT_MCP_PORT, McpServerHandle, UltraLogMcpServer, start_mcp_server};
