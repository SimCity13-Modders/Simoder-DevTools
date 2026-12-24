#![forbid(unsafe_code)]

//! `simoder-authoring-mcp` binary: host-side stdio MCP server (newline-delimited JSON-RPC 2.0).

use std::io::{self, BufReader, BufWriter};

fn main() -> std::process::ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    match simoder_authoring_mcp::serve(BufReader::new(stdin.lock()), BufWriter::new(stdout.lock()))
    {
        Ok(_) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("simoder-authoring-mcp: stdio transport error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
