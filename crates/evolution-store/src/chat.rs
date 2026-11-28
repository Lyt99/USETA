//! Durable conversation history and explicitly claimed, reviewable tool calls.

use std::{path::Path, time::Duration};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRecord {
    pub id: i64,
    pub message: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingTool {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSnapshot {
    pub messages: Vec<ChatRecord>,
    pub pending: Option<PendingTool>,
}

pub struct ChatStore {
    conn: Connection,
}

impl ChatStore {
    /// Initialize independent tables without changing the database's schema version.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let mut conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS agent_chat_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                message TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS agent_chat_pending (
                singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                id TEXT NOT NULL,
                name TEXT NOT NULL,
                arguments TEXT NOT NULL,
                state TEXT NOT NULL CHECK(state IN ('pending', 'running'))
            );").map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Self { conn })
    }

    /// Read messages and pending state from the same database snapshot.
    pub fn snapshot(&self) -> Result<ChatSnapshot, String> {
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let messages = {
            let mut stmt = tx.prepare("SELECT id, message FROM agent_chat_messages ORDER BY id").map_err(|e| e.to_string())?;
            let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
            let mut messages = Vec::new();
            for row in rows {
                let (id, message) = row.map_err(|e| e.to_string())?;
                let message = serde_json::from_str(&message).map_err(|e| format!("invalid stored chat message {id}: {e}"))?;
                messages.push(ChatRecord { id, message });
            }
            messages
        };
        let pending = read_pending(&tx)?;
        if let Some(pending) = &pending {
            let last = messages.last().ok_or("stored pending tool has no assistant message")?;
            validate_pending_assistant(&last.message, pending)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(ChatSnapshot { messages, pending })
    }

    /// Append a normal message only when no tool call is awaiting a result.
    pub fn append_message(&mut self, message: Value) -> Result<(), String> {
        if message.get("role").and_then(Value::as_str) == Some("tool")
            || (message.get("role").and_then(Value::as_str) == Some("assistant")
                && message.get("tool_calls").is_some_and(|calls| !calls.is_null() && calls.as_array().map_or(true, |calls| !calls.is_empty()))) {
            return Err("tool calls and results must be recorded as a paired exchange".into());
        }
        let message = serialize(&message)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        require_no_pending(&tx)?;
        tx.execute("INSERT INTO agent_chat_messages(message) VALUES (?1)", [&message]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// Atomically record an assistant tool call and its immediate tool result.
    pub fn append_exchange(&mut self, assistant: Value, tool: Value) -> Result<(), String> {
        let id = assistant_tool(&assistant)?.0;
        validate_tool_message(&tool, id)?;
        let assistant = serialize(&assistant)?;
        let tool = serialize(&tool)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        require_no_pending(&tx)?;
        tx.execute("INSERT INTO agent_chat_messages(message) VALUES (?1)", [&assistant]).map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO agent_chat_messages(message) VALUES (?1)", [&tool]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// Persist the assistant's call and its approval request together.
    pub fn begin_tool(&mut self, assistant: Value, pending: PendingTool) -> Result<(), String> {
        if pending.state != "pending" {
            return Err("a new tool request must be pending".into());
        }
        validate_pending_assistant(&assistant, &pending)?;
        let assistant = serialize(&assistant)?;
        let arguments = serialize(&pending.arguments)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        require_no_pending(&tx)?;
        tx.execute("INSERT INTO agent_chat_messages(message) VALUES (?1)", [&assistant]).map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO agent_chat_pending(singleton, id, name, arguments, state) VALUES (1, ?1, ?2, ?3, 'pending')", params![pending.id, pending.name, arguments]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// Claim a specific pending call exactly once, before any external action.
    pub fn claim_tool(&mut self, id: &str) -> Result<PendingTool, String> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let mut pending = read_pending(&tx)?.ok_or("no pending tool request")?;
        if pending.id != id || pending.state != "pending" {
            return Err("tool request does not match a pending call".into());
        }
        let changed = tx.execute("UPDATE agent_chat_pending SET state = 'running' WHERE singleton = 1 AND id = ?1 AND state = 'pending'", [id]).map_err(|e| e.to_string())?;
        if changed != 1 { return Err("tool request could not be claimed".into()); }
        pending.state = "running".into();
        tx.commit().map_err(|e| e.to_string())?;
        Ok(pending)
    }

    /// Complete a claimed call; a crash cannot leave a result without clearing it.
    pub fn finish_tool(&mut self, id: &str, tool: Value) -> Result<(), String> {
        validate_tool_message(&tool, id)?;
        let tool = serialize(&tool)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let pending = read_pending(&tx)?.ok_or("no running tool request")?;
        if pending.id != id || pending.state != "running" {
            return Err("tool request does not match a running call".into());
        }
        tx.execute("INSERT INTO agent_chat_messages(message) VALUES (?1)", [&tool]).map_err(|e| e.to_string())?;
        let changed = tx.execute("DELETE FROM agent_chat_pending WHERE singleton = 1 AND id = ?1 AND state = 'running'", [id]).map_err(|e| e.to_string())?;
        if changed != 1 { return Err("tool request could not be finished".into()); }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Clear conversation history only; pending or interrupted calls must be resolved first.
    pub fn clear(&mut self) -> Result<(), String> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        require_no_pending(&tx)?;
        tx.execute("DELETE FROM agent_chat_messages", []).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }
}

fn serialize(value: &Value) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

fn read_pending(conn: &Connection) -> Result<Option<PendingTool>, String> {
    let row = conn.query_row("SELECT id, name, arguments, state FROM agent_chat_pending WHERE singleton = 1", [], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?))
    }).optional().map_err(|e| e.to_string())?;
    row.map(|(id, name, arguments, state)| {
        if id.is_empty() || name.is_empty() || !matches!(state.as_str(), "pending" | "running") {
            return Err("invalid stored pending tool".into());
        }
        let arguments = serde_json::from_str(&arguments).map_err(|e| format!("invalid stored tool arguments: {e}"))?;
        Ok(PendingTool { id, name, arguments, state })
    }).transpose()
}

fn require_no_pending(conn: &Connection) -> Result<(), String> {
    if read_pending(conn)?.is_some() { return Err("a tool request is already pending or running".into()); }
    Ok(())
}

fn assistant_tool(assistant: &Value) -> Result<(&str, &str, &str), String> {
    if assistant.get("role").and_then(Value::as_str) != Some("assistant") {
        return Err("tool call must belong to an assistant message".into());
    }
    let calls = assistant.get("tool_calls").and_then(Value::as_array).ok_or("assistant message has no tool calls")?;
    if calls.len() != 1 || calls[0].get("type").and_then(Value::as_str) != Some("function") {
        return Err("assistant message must contain exactly one function call".into());
    }
    let call = &calls[0];
    let id = call.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or("tool call has no id")?;
    let function = call.get("function").ok_or("tool call has no function")?;
    let name = function.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or("tool call has no function name")?;
    let arguments = function.get("arguments").and_then(Value::as_str).ok_or("tool call has no function arguments")?;
    Ok((id, name, arguments))
}

fn validate_pending_assistant(assistant: &Value, pending: &PendingTool) -> Result<(), String> {
    let (id, name, arguments) = assistant_tool(assistant)?;
    let arguments: Value = serde_json::from_str(arguments).map_err(|e| format!("invalid tool call arguments: {e}"))?;
    if id != pending.id || name != pending.name || arguments != pending.arguments {
        return Err("pending tool does not match assistant call".into());
    }
    Ok(())
}

fn validate_tool_message(tool: &Value, id: &str) -> Result<(), String> {
    if id.is_empty() || tool.get("role").and_then(Value::as_str) != Some("tool")
        || tool.get("tool_call_id").and_then(Value::as_str) != Some(id)
        || tool.get("content").and_then(Value::as_str).is_none() {
        return Err("tool result does not match the assistant call".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Barrier};

    fn assistant(id: &str) -> Value {
        json!({"role":"assistant", "content":null, "tool_calls":[{"id":id,"type":"function","function":{"name":"fetch","arguments":"{\"url\":\"https://example.com\"}"}}]})
    }
    fn pending(id: &str) -> PendingTool {
        PendingTool { id: id.into(), name: "fetch".into(), arguments: json!({"url":"https://example.com"}), state: "pending".into() }
    }
    fn result(id: &str) -> Value {
        json!({"role":"tool", "tool_call_id":id, "content":"done"})
    }

    #[test]
    fn multiple_turns_survive_reopen_and_clear_preserves_other_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA user_version = 7; CREATE TABLE unrelated (value TEXT); INSERT INTO unrelated VALUES ('keep');").unwrap();
        drop(conn);
        let mut store = ChatStore::open(&path).unwrap();
        let user = json!({"role":"user", "content":"hello"});
        let reply = json!({"role":"assistant", "content":"hello back"});
        store.append_message(user.clone()).unwrap();
        store.append_exchange(assistant("one"), result("one")).unwrap();
        store.append_message(reply.clone()).unwrap();
        drop(store);
        let mut store = ChatStore::open(&path).unwrap();
        let snapshot = store.snapshot().unwrap();
        assert_eq!(snapshot.messages.iter().map(|r| r.message.clone()).collect::<Vec<_>>(), vec![user, assistant("one"), result("one"), reply]);
        assert!(snapshot.messages.windows(2).all(|pair| pair[0].id < pair[1].id));
        assert_eq!(snapshot.pending, None);
        store.clear().unwrap();
        assert!(store.snapshot().unwrap().messages.is_empty());
        assert_eq!(store.conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), 7);
        assert_eq!(store.conn.query_row("SELECT value FROM unrelated", [], |r| r.get::<_, String>(0)).unwrap(), "keep");
    }

    #[test]
    fn pending_and_running_survive_reopen_and_claim_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.sqlite");
        let mut store = ChatStore::open(&path).unwrap();
        store.begin_tool(assistant("one"), pending("one")).unwrap();
        assert!(store.begin_tool(assistant("two"), pending("two")).is_err());
        assert!(store.clear().is_err());
        assert!(store.append_message(json!({"role":"user","content":"later"})).is_err());
        assert!(store.finish_tool("one", result("one")).is_err());
        drop(store);
        let mut store = ChatStore::open(&path).unwrap();
        assert_eq!(store.snapshot().unwrap().pending, Some(pending("one")));
        assert!(store.claim_tool("wrong").is_err());
        assert_eq!(store.claim_tool("one").unwrap().state, "running");
        assert!(store.claim_tool("one").is_err());
        assert!(store.clear().is_err());
        drop(store);
        let mut store = ChatStore::open(&path).unwrap();
        assert_eq!(store.snapshot().unwrap().pending.unwrap().state, "running");
        assert!(store.finish_tool("wrong", result("wrong")).is_err());
        assert!(store.finish_tool("one", result("wrong")).is_err());
        store.finish_tool("one", result("one")).unwrap();
        assert!(store.finish_tool("one", result("one")).is_err());
        assert_eq!(store.snapshot().unwrap().messages.len(), 2);
        store.clear().unwrap();
    }

    #[test]
    fn concurrent_claim_has_one_winner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.sqlite");
        let mut initial = ChatStore::open(&path).unwrap();
        initial.begin_tool(assistant("one"), pending("one")).unwrap();
        drop(initial);
        let barrier = Arc::new(Barrier::new(2));
        let threads: Vec<_> = (0..2).map(|_| {
            let path = path.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut store = ChatStore::open(path).unwrap();
                barrier.wait();
                store.claim_tool("one").is_ok()
            })
        }).collect();
        assert_eq!(threads.into_iter().map(|thread| thread.join().unwrap()).filter(|won| *won).count(), 1);
    }

    #[test]
    fn writes_roll_back_on_failure_and_reject_unpaired_results() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.sqlite");
        let mut store = ChatStore::open(&path).unwrap();
        assert!(store.append_exchange(assistant("one"), result("wrong")).is_err());
        assert!(store.append_message(result("one")).is_err());
        assert!(store.append_message(assistant("one")).is_err());
        assert!(store.begin_tool(assistant("one"), pending("wrong")).is_err());
        store.conn.execute_batch("CREATE TRIGGER fail_pending BEFORE INSERT ON agent_chat_pending BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
        assert!(store.begin_tool(assistant("one"), pending("one")).is_err());
        assert!(store.snapshot().unwrap().messages.is_empty());
        store.conn.execute_batch("DROP TRIGGER fail_pending; CREATE TRIGGER fail_result BEFORE INSERT ON agent_chat_messages WHEN NEW.message LIKE '%tool_call_id%' BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
        assert!(store.append_exchange(assistant("one"), result("one")).is_err());
        assert!(store.snapshot().unwrap().messages.is_empty());
        store.conn.execute_batch("DROP TRIGGER fail_result;").unwrap();
        store.begin_tool(assistant("one"), pending("one")).unwrap();
        store.claim_tool("one").unwrap();
        store.conn.execute_batch("CREATE TRIGGER fail_delete BEFORE DELETE ON agent_chat_pending BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
        assert!(store.finish_tool("one", result("one")).is_err());
        let snapshot = store.snapshot().unwrap();
        assert_eq!(snapshot.messages.len(), 1);
        assert_eq!(snapshot.pending.unwrap().state, "running");
        store.conn.execute_batch("DROP TRIGGER fail_delete;").unwrap();
        store.finish_tool("one", result("one")).unwrap();
    }

    #[test]
    fn corrupt_json_is_reported_not_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ChatStore::open(dir.path().join("chat.sqlite")).unwrap();
        store.conn.execute("INSERT INTO agent_chat_messages(message) VALUES ('not json')", []).unwrap();
        assert!(store.snapshot().is_err());
        store.conn.execute("DELETE FROM agent_chat_messages", []).unwrap();
        store.begin_tool(assistant("one"), pending("one")).unwrap();
        store.conn.execute("UPDATE agent_chat_pending SET arguments = 'not json'", []).unwrap();
        assert!(store.snapshot().is_err());
        assert!(store.claim_tool("one").is_err());
        assert!(store.clear().is_err());
    }
}
