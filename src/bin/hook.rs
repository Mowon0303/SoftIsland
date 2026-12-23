use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HookOut {
    agent: String,
    event_name: String,
    session_id: String,
    workspace: String,
    model: String,
    tool_name: String,
    step_idx: i32,
    termination_reason: String,
    error: Option<String>,
    message: String,
    timestamp_utc_ms: i64,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let agent = args
        .get(1)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "unknown".to_string());
    let event_arg = args.get(2).cloned().unwrap_or_default();

    let _ = run(&agent, &event_arg);

    // Antigravity expects strict valid JSON on stdout ({} preserves default permissions).
    if agent == "agy" || agent == "antigravity" {
        let _ = io::stdout().write_all(b"{}");
        let _ = io::stdout().flush();
    }
}

fn run(agent: &str, event_arg: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut raw = String::new();
    let _ = io::stdin().read_to_string(&mut raw);
    let val: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);

    let session_id = first_non_empty(&[
        get_str(&val, "conversationId"),
        get_str(&val, "session_id"),
        get_str(&val, "sessionId"),
        Some("default".to_string()),
    ]);

    let workspace_raw = first_non_empty(&[
        val.get("workspacePaths")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        get_str(&val, "cwd"),
    ]);
    let workspace = Path::new(&workspace_raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();

    let tool_name = first_non_empty(&[
        val.get("toolCall")
            .and_then(|v| v.get("name"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        get_str(&val, "tool_name"),
        get_str(&val, "toolName"),
    ]);

    let model = first_non_empty(&[get_str(&val, "modelName"), get_str(&val, "model")]);

    let event_name = first_non_empty(&[
        if event_arg.is_empty() {
            None
        } else {
            Some(event_arg.to_string())
        },
        get_str(&val, "hookEventName"),
        get_str(&val, "hook_event_name"),
    ]);

    let step_idx = get_i32(&val, "stepIdx")
        .or_else(|| get_i32(&val, "initialNumSteps"))
        .or_else(|| get_i32(&val, "invocationNum"))
        .unwrap_or(0);

    let termination_reason = first_non_empty(&[
        get_str(&val, "terminationReason"),
        get_str(&val, "stop_hook_active"),
    ]);

    let error = get_str(&val, "error").filter(|s| !s.trim().is_empty());
    let message = first_non_empty(&[get_str(&val, "message"), get_str(&val, "notification_type")]);

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let payload = HookOut {
        agent: agent.to_string(),
        event_name,
        session_id: session_id.clone(),
        workspace,
        model,
        tool_name,
        step_idx,
        termination_reason,
        error,
        message,
        timestamp_utc_ms: now_ms,
    };

    let local_app = std::env::var("LOCALAPPDATA")?;
    let hooks_dir = PathBuf::from(local_app).join("SoftIsland").join("hooks");
    fs::create_dir_all(&hooks_dir)?;

    let safe_id: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(36)
        .collect();
    let safe_id = if safe_id.is_empty() {
        "default".to_string()
    } else {
        safe_id
    };

    let target = hooks_dir.join(format!("{}_{}.json", agent, safe_id));
    let tmp = hooks_dir.join(format!(
        "{}_{}.{}.tmp",
        agent,
        safe_id,
        std::process::id()
    ));

    let json = serde_json::to_vec(&payload)?;
    fs::write(&tmp, &json)?;
    if fs::rename(&tmp, &target).is_err() {
        let _ = fs::remove_file(&target);
        if fs::rename(&tmp, &target).is_err() {
            let _ = fs::copy(&tmp, &target);
            let _ = fs::remove_file(&tmp);
        }
    }
    Ok(())
}

fn get_str(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| {
        if let Some(s) = x.as_str() {
            Some(s.to_string())
        } else if x.is_boolean() || x.is_number() {
            Some(x.to_string())
        } else {
            None
        }
    })
}

fn get_i32(v: &Value, key: &str) -> Option<i32> {
    v.get(key).and_then(|x| x.as_i64()).map(|n| n as i32)
}

fn first_non_empty(opts: &[Option<String>]) -> String {
    for o in opts {
        if let Some(s) = o {
            let t = s.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    String::new()
}
