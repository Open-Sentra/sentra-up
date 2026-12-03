//! Read-only MCP bridge for Zed's Agent panel. Operator actions remain terminal tasks.
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};

const PROTOCOL: &str = "2025-06-18";

fn tools() -> Value {
    json!([
        {"name":"sentra_services","description":"Read Sentra systemd service states on this Linux host.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"sentra_operations","description":"Read recent Sentra Up operations for this user, or one operation by ID.","inputSchema":{"type":"object","properties":{"id":{"type":"integer","minimum":1}},"additionalProperties":false}},
        {"name":"sentra_packages","description":"List prepared Sentra packages in an output directory.","inputSchema":{"type":"object","properties":{"output_root":{"type":"string","description":"Absolute path to sentra-up-output."}},"required":["output_root"],"additionalProperties":false}},
        {"name":"sentra_plan","description":"Show the static installation plan for a Sentra engine.","inputSchema":{"type":"object","properties":{"engine":{"type":"string","enum":["control-plane","physics","tap","cartograph","web"]}},"required":["engine"],"additionalProperties":false}}
    ])
}

fn call(name: &str, args: &Value) -> Result<Value> {
    ensure!(args.is_object(), "Tool arguments must be an object.");
    match name {
        "sentra_services" => Ok(crate::monitor::services()),
        "sentra_operations" => {
            let id = args
                .get("id")
                .map(|v| {
                    v.as_i64()
                        .filter(|n| *n > 0)
                        .ok_or_else(|| anyhow::anyhow!("id must be a positive integer."))
                })
                .transpose()?;
            let db = crate::activity::Journal::open()?;
            if let Some(id) = id {
                crate::activity::detail(&db, id)
            } else {
                Ok(serde_json::to_value(db.operations(None, None)?)?)
            }
        }
        "sentra_packages" => {
            let root = args
                .get("output_root")
                .and_then(Value::as_str)
                .unwrap_or("");
            ensure!(
                Path::new(root).is_absolute(),
                "output_root must be an absolute path."
            );
            Ok(serde_json::to_value(crate::monitor::packages(Path::new(
                root,
            ))?)?)
        }
        "sentra_plan" => {
            let engine = args.get("engine").and_then(Value::as_str).unwrap_or("");
            let engine = crate::catalog::engine(engine)?;
            let mut plan = serde_json::to_value(engine)?;
            plan["package_assets"] =
                serde_json::to_value(crate::catalog::package_assets(engine).collect::<Vec<_>>())?;
            Ok(plan)
        }
        _ => anyhow::bail!("Unknown Sentra tool: {name}"),
    }
}

fn response(request: &Value) -> Option<Value> {
    let id = request.get("id")?.clone();
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = match method {
        "initialize" => {
            json!({"protocolVersion":PROTOCOL,"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"sentra-up","version":env!("SENTRAUP_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":tools()}),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call(name, &args) {
                Ok(value) => json!({"content":[{"type":"text","text":value.to_string()}]}),
                Err(err) => {
                    json!({"content":[{"type":"text","text":format!("{err:#}")}],"isError":true})
                }
            }
        }
        _ => {
            return Some(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
            )
        }
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub fn serve() -> Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(_) => {
                writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})
                )?;
                stdout.flush()?;
                continue;
            }
        };
        if let Some(reply) = response(&request) {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_handshake_and_tool_schema() {
        let init = response(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL);
        let list = response(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 4);
        assert!(response(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
    }

    #[test]
    fn rejects_unknown_or_invalid_tool_calls() {
        for (name, arguments) in [
            ("sentra_start", json!({})),
            ("sentra_packages", json!({"output_root":"relative"})),
        ] {
            let reply = response(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":name,"arguments":arguments}})).unwrap();
            assert_eq!(reply["result"]["isError"], true);
        }
    }
}
