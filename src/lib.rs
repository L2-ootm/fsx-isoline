//! FSX Isoline: adaptive file-system walker, duplicate hashing, persistent SQLite index, memory vault
//! and an MCP server for AI agents. The `fsx` binary is the user-facing CLI.
pub mod embed;
pub mod hash;
pub mod mcp;
pub mod mem;
pub mod store;
pub mod walk;
