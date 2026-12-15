//! `quarry-mcp`: Quarry's read-only MCP server for Claude Code (ADR-0034).

#[tokio::main]
async fn main() {
    if let Err(e) = quarry_lib::mcp::serve().await {
        eprintln!("quarry-mcp: {e}");
        std::process::exit(1);
    }
}
