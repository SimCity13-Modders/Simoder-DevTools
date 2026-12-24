#![forbid(unsafe_code)]

//! Host-side stdio MCP server for Schema 4 authoring.
//!
//! This crate is the **host-side MCP surface** of the single-rule-source contract: it exposes one
//! tool, `region_validate`, that takes a Schema 4 mod directory path and returns the same findings
//! as the loader and the CLI. It runs without a game session or Simoder runtime.
//!
//! Transport: newline-delimited JSON-RPC 2.0 on stdin/stdout (MCP stdio). Supported requests:
//!
//! - `initialize` — protocol version echo (or `2025-06-18`), `capabilities: { tools: {} }`,
//!   `serverInfo`; notifications such as `notifications/initialized` are accepted silently;
//! - `ping` — `{}`;
//! - `tools/list` — the `region_validate` tool with its JSON input schema;
//! - `tools/call` `region_validate` — arguments `{ "path": "<mod directory>" }`.
//!
//! `region_validate` calls [`simoder_convert::inspect_schema4_mods`] (the same mapping the CLI
//! `simoder-convert inspect --json` writes), which calls the runtime validator
//! `simoder_mods::schema4::load_region_mod`. The tool result carries that report as
//! `structuredContent` and as compact JSON text in `content[0].text`; the report keeps the
//! `simoder.convert.schema4-inspect.v1` contract (rule ids, locations, messages, lexical region
//! order) plus a top-level `valid` boolean for a clear pass/fail result. Findings (rejected
//! regions / mod-level errors) are a **successful** tool call (`isError: false`, `valid: false`);
//! `isError: true` is reserved for unreadable/invalid path arguments or protocol-level problems.
//!
//! Safety: the tool is read-only (the validator only reads the mod tree), accepts a single mod
//! directory path of at most [`MAX_PATH_BYTES`] bytes, rejects symlink/reparse-point roots before
//! reading, and bounds request lines to [`MAX_LINE_BYTES`]. It never writes files or starts
//! processes. The in-game `Simoder-DevTools-MCP` (`simoder-mcp` native DLL) is a separate,
//! game-session surface and is not changed by this crate.

use std::io::{self, BufRead, Write};
use std::path::Path;

use serde_json::{Value, json};

mod validate;

pub use validate::{
    MAX_PATH_BYTES, RegionValidateError, RegionValidateOutcome, validate_region_mod,
};

/// Maximum accepted JSON-RPC request line length in bytes (longer lines are a parse error).
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

/// MCP protocol version returned when the client does not request a specific one.
pub const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";

/// Server name reported in `initialize`.
pub const SERVER_NAME: &str = "simoder-authoring-mcp";

/// Name of the single authoring tool.
pub const TOOL_REGION_VALIDATE: &str = "region_validate";

/// Read one bounded line from `reader`; `Ok(None)` at end of input.
///
/// Lines longer than [`MAX_LINE_BYTES`] are drained and reported as an error (the caller answers
/// with a parse error) so a hostile peer cannot make the server buffer unbounded input.
fn read_bounded_line<R: BufRead>(reader: &mut R) -> io::Result<Option<Result<String, ()>>> {
    let mut buffer = Vec::new();
    let read = reader.read_until(b'\n', &mut buffer)?;
    if read == 0 {
        return Ok(None);
    }
    if buffer.len() > MAX_LINE_BYTES {
        return Ok(Some(Err(())));
    }
    Ok(Some(String::from_utf8(buffer).map_err(|_| ())))
}

/// JSON-RPC error response object.
fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() },
    })
}

/// JSON-RPC success response object.
fn success_response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Build the `tools/list` tool descriptor for `region_validate`.
fn region_validate_tool() -> Value {
    json!({
        "name": TOOL_REGION_VALIDATE,
        "description": "Validate one Schema 4 region mod directory with the runtime validator \
                        (simoder-mods::schema4::load_region_mod). Returns the same \
                        simoder.convert.schema4-inspect.v1 findings (rule, location, message, \
                        deterministic order) as `simoder-convert inspect --json`, plus a top-level \
                        `valid` boolean. Host-side only: no game session or Simoder runtime needed.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the Schema 4 mod directory (contains mod.toml)."
                }
            },
            "required": ["path"],
            "additionalProperties": false
        }
    })
}

/// Handle one JSON-RPC line and return the response value, or `None` for notifications.
///
/// Exposed for in-process tests and embedders; the binary passes stdin lines through this function.
pub fn handle_line(line: &str) -> Option<Value> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let request: Value = match serde_json::from_str(trimmed) {
        Ok(value) => value,
        Err(_) => {
            return Some(error_response(
                Value::Null,
                -32700,
                "parse error: invalid JSON",
            ));
        }
    };
    let Some(object) = request.as_object() else {
        return Some(error_response(
            Value::Null,
            -32600,
            "invalid request: expected a JSON object",
        ));
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error_response(
            object.get("id").cloned().unwrap_or(Value::Null),
            -32600,
            "invalid request: jsonrpc must be \"2.0\"",
        ));
    }
    // Notifications (no `id`) need no response, including `notifications/initialized`.
    let id = object.get("id").cloned()?;
    let method = match object.get("method").and_then(Value::as_str) {
        Some(method) => method,
        None => {
            return Some(error_response(
                id,
                -32600,
                "invalid request: missing method",
            ));
        }
    };
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let protocol_version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|version| !version.is_empty())
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            success_response(
                id,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "Host-side Schema 4 authoring server. Call region_validate \
                                     with { \"path\": \"<mod directory>\" } to validate a mod with \
                                     the runtime's single rule source.",
                }),
            )
        }
        "ping" => success_response(id, json!({})),
        "tools/list" => success_response(id, json!({ "tools": [region_validate_tool()] })),
        "tools/call" => call_tool(id, &params),
        other => error_response(id, -32601, format!("method not found: {other}")),
    })
}

/// Dispatch `tools/call` for `region_validate`.
fn call_tool(id: Value, params: &Value) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return error_response(
            id,
            -32602,
            "invalid params: tools/call requires a tool name",
        );
    };
    if name != TOOL_REGION_VALIDATE {
        return error_response(id, -32602, format!("unknown tool: {name}"));
    }
    let Some(arguments) = params.get("arguments") else {
        return error_response(id, -32602, "invalid params: tools/call requires arguments");
    };
    let Some(arguments) = arguments.as_object() else {
        return error_response(id, -32602, "invalid params: arguments must be an object");
    };
    if let Some(extra) = arguments.keys().find(|key| key.as_str() != "path") {
        return error_response(
            id,
            -32602,
            format!("invalid params: unknown argument '{extra}' (only 'path' is accepted)"),
        );
    }
    let Some(path) = arguments.get("path").and_then(Value::as_str) else {
        return error_response(
            id,
            -32602,
            "invalid params: region_validate requires string 'path'",
        );
    };
    match validate_region_mod(Path::new(path)) {
        Ok(outcome) => {
            let value = outcome.to_json();
            success_response(
                id,
                json!({
                    "content": [{ "type": "text", "text": value.to_string() }],
                    "structuredContent": value,
                    "isError": false,
                }),
            )
        }
        Err(error) => success_response(
            id,
            json!({
                "content": [{ "type": "text", "text": format!("region_validate: {error}") }],
                "isError": true,
            }),
        ),
    }
}

/// Serve newline-delimited JSON-RPC 2.0 from `reader` to `writer` until end of input.
///
/// Bounded line reads; blank lines are ignored; non-notification requests always get a response.
/// Returns the number of responses written.
pub fn serve<R: BufRead, W: Write>(mut reader: R, mut writer: W) -> io::Result<usize> {
    let mut responses = 0;
    while let Some(line) = read_bounded_line(&mut reader)? {
        let response = match line {
            Ok(text) => handle_line(&text),
            Err(()) => Some(error_response(
                Value::Null,
                -32700,
                format!("parse error: request line exceeds {MAX_LINE_BYTES} bytes or is not UTF-8"),
            )),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut writer, &response).map_err(io::Error::other)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
            responses += 1;
        }
    }
    Ok(responses)
}
