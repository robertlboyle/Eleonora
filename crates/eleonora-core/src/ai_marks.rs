//! The AI mark: every message an AI agent or model wrote, traced back to the log (docs/AI.md).
//!
//! - **Kept in the library, never in the message**: a row of `ai_marks` (who wrote it, the model
//!   and provider it named, the task, when, the API log line of the request), nothing in the
//!   message's headers or text, so recipients never see it.
//! - **Follows the message**: while it's a draft or waits in Out the row names its `pending_ops`
//!   id (moved when the draft goes to Out, back to a draft, or a send waits for the user); once
//!   sent, its Message-ID, by which the sent copy that comes back from the server is found.
//! - **Indelible**: nothing takes a row away (no method, command, or plugin); a draft the user
//!   changes before sending is marked edited, not unmarked.
//! - Made only by Eleonora, for an API client that said it's an AI agent (`v1.auth.request` with
//!   `agent: true`; the MCP connector always does): whatever such a client saves as a draft or
//!   sends gets one, with the model it says wrote it.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;

use crate::error::Result;
use crate::library::{Library, now};

/// One AI mark, as Eleonora shows it.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct AiMark {
    pub id: i64,
    /// The program (API client) that wrote it, as the user granted it.
    pub agent: String,
    /// The app it spoke for (an MCP client's own name, "Claude", "LM Studio"…), when known.
    pub app: String,
    /// The model and provider the agent said wrote it ("" when it didn't say).
    pub model: String,
    pub provider: String,
    /// What it was for ("reply", "acknowledgement", a rule's name…).
    pub task: String,
    pub created: i64,
    /// The API log line of the request that wrote it.
    pub log: Option<i64>,
    /// The user changed it before it went.
    pub edited: bool,
    /// When it was sent (None: still a draft or in Out).
    pub sent: Option<i64>,
    pub message_id: Option<String>,
}

/// Added in schema version 30.
pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS ai_marks (
    id INTEGER PRIMARY KEY,
    op INTEGER,                      -- pending_ops id while a draft or in Out
    api_send INTEGER,                -- api_sends id while the user is asked to send it
    message_id TEXT,                 -- once sent: its Message-ID (no angle brackets)
    client INTEGER,                  -- api_clients.id
    agent TEXT NOT NULL,
    app TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    provider TEXT NOT NULL DEFAULT '',
    task TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL,
    log INTEGER,                     -- api_log.id (kept past the log's 90 days)
    edited INTEGER NOT NULL DEFAULT 0,
    sent INTEGER
);
CREATE INDEX IF NOT EXISTS ai_marks_op ON ai_marks (op);
CREATE INDEX IF NOT EXISTS ai_marks_message_id ON ai_marks (message_id);
"#;

const COLUMNS: &str = "id, agent, app, model, provider, task, created, log, edited, sent, message_id";

fn row(r: &rusqlite::Row) -> rusqlite::Result<AiMark> {
    Ok(AiMark {
        id: r.get(0)?,
        agent: r.get(1)?,
        app: r.get(2)?,
        model: r.get(3)?,
        provider: r.get(4)?,
        task: r.get(5)?,
        created: r.get(6)?,
        log: r.get(7)?,
        edited: r.get(8)?,
        sent: r.get(9)?,
        message_id: r.get(10)?,
    })
}

/// A short, clean value from what an agent said (it names itself; never trusted further).
fn said(v: &Value, key: &str) -> String {
    let text = v[key].as_str().unwrap_or_default().trim();
    crate::text_repair::clean(&text.chars().filter(|c| !c.is_control()).take(120).collect::<String>(), 480)
}

impl Library {
    /// Marks a draft (or a message in Out: `op`) or a send waiting for the user (`api_send`) as
    /// written by the agent `client` (`agent`: its name); `said`: what it told about itself
    /// ({model, provider, task, app}). A draft already marked keeps its mark.
    pub fn ai_mark_new(&self, op: Option<i64>, api_send: Option<i64>, client: Option<i64>, agent: &str, said_by: &Value) -> Result<i64> {
        if let Some(op) = op {
            if let Some(id) = self.conn.query_row("SELECT id FROM ai_marks WHERE op = ?1", params![op], |r| r.get(0)).optional()? {
                return Ok(id);
            }
        }
        self.conn.execute(
            "INSERT INTO ai_marks (op, api_send, client, agent, app, model, provider, task, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![op, api_send, client, agent, said(said_by, "app"), said(said_by, "model"), said(said_by, "provider"), said(said_by, "task"), now()],
        )?;
        let id = self.conn.last_insert_rowid();
        // (Eleonora's own Draft with AI: the log line of the request, and whether the user
        // changed the words it wrote)
        if let Some(log) = said_by["log"].as_i64() {
            self.conn.execute("UPDATE ai_marks SET log = ?2 WHERE id = ?1", params![id, log])?;
        }
        if said_by["edited"].as_bool() == Some(true) {
            self.conn.execute("UPDATE ai_marks SET edited = 1 WHERE id = ?1", params![id])?;
        }
        Ok(id)
    }

    /// The message window's Draft with AI (`ai`: {model, provider, log, edited}): the draft or
    /// queued message `op` gets its mark (once), and is marked edited when the user changed the
    /// words the model wrote.
    pub fn ai_mark_window(&self, op: i64, ai: &Value) -> Result<()> {
        match self.ai_mark_of_op(op)? {
            Some(mark) => {
                if ai["edited"].as_bool() == Some(true) && !mark.edited {
                    self.conn.execute("UPDATE ai_marks SET edited = 1 WHERE id = ?1", params![mark.id])?;
                }
            }
            None => {
                let mut said = ai.clone();
                said["task"] = "Draft with AI".into();
                said["app"] = "Eleonora".into();
                self.ai_mark_new(Some(op), None, None, "Eleonora (Draft with AI)", &said)?;
            }
        }
        Ok(())
    }

    /// The mark follows a draft that became another `pending_ops` row (into Out, back to a
    /// draft).
    pub fn ai_mark_moved(&self, from_op: i64, to_op: i64) -> Result<()> {
        self.conn.execute("UPDATE ai_marks SET op = ?2 WHERE op = ?1 AND sent IS NULL", params![from_op, to_op])?;
        Ok(())
    }

    /// A send the user was asked about went into Out as `op`.
    pub(crate) fn ai_mark_send_queued(&self, api_send: i64, op: i64) -> Result<()> {
        self.conn.execute("UPDATE ai_marks SET op = ?2, api_send = NULL WHERE api_send = ?1", params![api_send, op])?;
        Ok(())
    }

    /// The user saved a marked draft (`op`) with this text: when it differs from what was there,
    /// the mark says it was edited (never taken off).
    pub fn ai_mark_note_edit(&self, op: i64, draft: &crate::compose::Draft) -> Result<()> {
        let marked: Option<i64> = self.conn.query_row("SELECT id FROM ai_marks WHERE op = ?1 AND edited = 0", params![op], |r| r.get(0)).optional()?;
        let Some(mark) = marked else { return Ok(()) };
        let stored: Option<String> = self
            .conn
            .query_row("SELECT payload FROM pending_ops WHERE id = ?1", params![op], |r| r.get(0))
            .optional()?;
        let Some(stored) = stored else { return Ok(()) };
        let v: Value = serde_json::from_str(&stored).unwrap_or_default();
        let before = if v["draft"].is_object() { &v["draft"] } else { &v };
        let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let changed = words(before["text"].as_str().unwrap_or_default()) != words(&draft.text)
            || words(before["subject"].as_str().unwrap_or_default()) != words(&draft.subject)
            || (draft.text.trim().is_empty() && words(before["html"].as_str().unwrap_or_default()) != words(&draft.html))
            || words(before["to"].as_str().unwrap_or_default()) != words(&draft.to);
        if changed {
            self.conn.execute("UPDATE ai_marks SET edited = 1 WHERE id = ?1", params![mark])?;
        }
        Ok(())
    }

    /// A message from Out (`op`) went with this Message-ID: from now on the mark is found by it
    /// (the sent copy in Sent, on any computer once filing sync carries it).
    pub fn ai_mark_sent(&self, op: i64, message_id: &str) -> Result<()> {
        let id = crate::parse::normalize_id(message_id);
        self.conn.execute("UPDATE ai_marks SET message_id = ?2, sent = ?3, op = NULL WHERE op = ?1", params![op, id, now()])?;
        Ok(())
    }

    /// The API log line of the request that made a client's newest marks (set right after the
    /// call is logged).
    pub(crate) fn ai_mark_logged(&self, client: i64, since: i64, log: i64) -> Result<()> {
        self.conn.execute("UPDATE ai_marks SET log = ?3 WHERE client = ?1 AND created >= ?2 AND log IS NULL", params![client, since, log])?;
        Ok(())
    }

    /// The mark on a draft or a message waiting in Out.
    pub fn ai_mark_of_op(&self, op: i64) -> Result<Option<AiMark>> {
        Ok(self.conn.query_row(&format!("SELECT {COLUMNS} FROM ai_marks WHERE op = ?1"), params![op], row).optional()?)
    }

    /// The mark on a message in the library (found by its Message-ID).
    pub fn ai_mark_of_message(&self, id: i64) -> Result<Option<AiMark>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {} FROM ai_marks a JOIN messages m ON m.message_id = a.message_id WHERE m.id = ?1 ORDER BY a.id DESC LIMIT 1", prefixed()),
                params![id],
                row,
            )
            .optional()?)
    }

    /// Which of these messages carry a mark, and its model (for the list's rows).
    pub fn ai_marked(&self, ids: &[i64]) -> Result<Vec<(i64, AiMark)>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(500) {
            let list = chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            let mut stmt = self.conn.prepare(&format!(
                "SELECT m.id, {} FROM ai_marks a JOIN messages m ON m.message_id = a.message_id WHERE m.id IN ({list})",
                prefixed()
            ))?;
            let rows = stmt.query_map([], |r| {
                let id: i64 = r.get(0)?;
                let mark = AiMark {
                    id: r.get(1)?,
                    agent: r.get(2)?,
                    app: r.get(3)?,
                    model: r.get(4)?,
                    provider: r.get(5)?,
                    task: r.get(6)?,
                    created: r.get(7)?,
                    log: r.get(8)?,
                    edited: r.get(9)?,
                    sent: r.get(10)?,
                    message_id: r.get(11)?,
                };
                Ok((id, mark))
            })?;
            out.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        Ok(out)
    }

    /// Replies to review: drafts an agent wrote, newest first (id, saved, draft JSON, mark).
    pub fn ai_drafts(&self) -> Result<Vec<(i64, i64, String, AiMark)>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT p.id, p.created, p.payload, {} FROM pending_ops p JOIN ai_marks a ON a.op = p.id WHERE p.kind = 'draft' ORDER BY p.created DESC",
            prefixed()
        ))?;
        let rows = stmt.query_map([], |r| {
            let mark = AiMark {
                id: r.get(3)?,
                agent: r.get(4)?,
                app: r.get(5)?,
                model: r.get(6)?,
                provider: r.get(7)?,
                task: r.get(8)?,
                created: r.get(9)?,
                log: r.get(10)?,
                edited: r.get(11)?,
                sent: r.get(12)?,
                message_id: r.get(13)?,
            };
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, mark))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The API log line a mark points to, and the agent's other lines around it (two minutes
    /// before to two after), for Show in the log.
    pub fn ai_mark_log(&self, mark: i64) -> Result<Vec<crate::api::LogLine>> {
        let (client, created, log): (Option<i64>, i64, Option<i64>) =
            self.conn.query_row("SELECT client, created, log FROM ai_marks WHERE id = ?1", params![mark], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let mut stmt = self.conn.prepare(
            "SELECT l.at, l.client, c.name, l.method, l.write, l.allowed, l.detail, l.id FROM api_log l LEFT JOIN api_clients c ON c.id = l.client
             WHERE l.id = ?3 OR (l.client = ?1 AND l.at BETWEEN ?2 - 120 AND ?2 + 120) ORDER BY l.id",
        )?;
        let rows = stmt.query_map(params![client, created, log], |r| {
            Ok(crate::api::LogLine { at: r.get(0)?, client: r.get(1)?, client_name: r.get(2)?, method: r.get(3)?, write: r.get(4)?, allowed: r.get(5)?, detail: r.get(6)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Message ids for the `ai:` search word: "" any, "edited", "unedited", else a model, agent,
    /// app, or provider containing it.
    pub(crate) fn ai_message_ids(&self, which: &str) -> Result<Vec<i64>> {
        let (condition, value) = match which {
            "" => ("1", None),
            "edited" => ("a.edited = 1", None),
            "unedited" => ("a.edited = 0", None),
            other => ("(lower(a.model) LIKE ?1 OR lower(a.agent) LIKE ?1 OR lower(a.app) LIKE ?1 OR lower(a.provider) LIKE ?1)", Some(format!("%{other}%"))),
        };
        let sql = format!("SELECT DISTINCT m.id FROM ai_marks a JOIN messages m ON m.message_id = a.message_id WHERE {condition}");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = match value {
            Some(v) => stmt.query_map(params![v], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?,
            None => stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?,
        };
        Ok(rows)
    }
}

fn prefixed() -> String {
    COLUMNS.split(", ").map(|c| format!("a.{c}")).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::Draft;
    use crate::library::Access;
    use crate::progress::Silent;
    use serde_json::json;

    #[test]
    fn a_mark_follows_its_draft_to_out_and_the_sent_message_and_notes_edits() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let draft = Draft { from: "me@x.com".into(), to: "ann@y.com".into(), subject: "Re: Quote".into(), text: "Thanks, we'll answer tomorrow.".into(), ..Default::default() };
        let op = library.save_draft(None, &serde_json::to_string(&draft).unwrap()).unwrap();
        let said = json!({ "model": "some-model-1", "provider": "Example AI", "task": "acknowledgement", "app": "Test agent" });
        library.ai_mark_new(Some(op), None, Some(7), "Helper", &said).unwrap();
        // the same draft saved again by the agent: one mark
        library.ai_mark_new(Some(op), None, Some(7), "Helper", &said).unwrap();
        assert_eq!(library.ai_drafts().unwrap().len(), 1);
        let mark = library.ai_mark_of_op(op).unwrap().unwrap();
        assert_eq!((mark.model.as_str(), mark.provider.as_str(), mark.task.as_str(), mark.edited), ("some-model-1", "Example AI", "acknowledgement", false));

        // the user saves it unchanged: not edited; changed: edited
        library.ai_mark_note_edit(op, &draft).unwrap();
        assert!(!library.ai_mark_of_op(op).unwrap().unwrap().edited);
        let mine = Draft { text: "Thanks! We'll answer by Friday.".into(), ..draft.clone() };
        library.ai_mark_note_edit(op, &mine).unwrap();
        assert!(library.ai_mark_of_op(op).unwrap().unwrap().edited);

        // into Out, then sent: found by its Message-ID
        let queued = library.queue_message(&mine, now()).unwrap();
        library.ai_mark_moved(op, queued).unwrap();
        assert!(library.ai_mark_of_op(queued).unwrap().is_some());
        library.ai_mark_sent(queued, "<123.abc@x.com>").unwrap();
        assert!(library.ai_mark_of_op(queued).unwrap().is_none());
        let sent: (Option<String>, Option<i64>) = library.conn.query_row("SELECT message_id, sent FROM ai_marks", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(sent.0.as_deref(), Some("123.abc@x.com"));
        assert!(sent.1.is_some());
    }

    /// A draft an AI agent saves through the API carries its mark, with the model it named; a
    /// program that isn't an agent leaves none.
    #[test]
    fn an_agents_draft_is_marked_and_a_programs_is_not() {
        use crate::api::{Grant, Limits, NoHost, Permission};
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let limits = Limits::default();
        let token_for = |agent: bool| {
            let asked = json!({ "name": if agent { "Agent" } else { "Script" }, "publisher": "Test", "reason": "test", "secret": "s", "agent": agent, "permissions": [{ "permission": "mail.compose" }] });
            let request = library.api_call(&limits, &NoHost, None, "v1.auth.request", &asked).unwrap()["request"].as_i64().unwrap();
            library.api_answer(request, Some(&[Grant { permission: Permission::Compose, accounts: vec![], folders: vec![] }])).unwrap();
            library.api_call(&limits, &NoHost, None, "v1.auth.collect", &json!({ "request": request, "secret": "s" })).unwrap()["token"].as_str().unwrap().to_string()
        };
        let draft = json!({ "from": "me@x.com", "to": "ann@y.com", "subject": "Hi", "text": "Hello" });
        let agent = token_for(true);
        let saved = library.api_call(&limits, &NoHost, Some(&agent), "v1.drafts.save", &json!({ "draft": draft, "ai": { "model": "m-2", "provider": "P" } })).unwrap();
        let script = token_for(false);
        library.api_call(&limits, &NoHost, Some(&script), "v1.drafts.save", &json!({ "draft": draft })).unwrap();
        let review = library.ai_drafts().unwrap();
        assert_eq!(review.len(), 1, "only the agent's");
        assert_eq!(review[0].0, saved["id"].as_i64().unwrap());
        assert_eq!((review[0].3.model.as_str(), review[0].3.agent.as_str()), ("m-2", "Agent"));
        assert!(review[0].3.log.is_some(), "traced to its log line");
    }

    #[test]
    fn what_an_agent_says_about_itself_is_kept_short_and_clean() {
        let v = json!({ "model": format!("m\u{7}odel{}", "x".repeat(300)) });
        let s = said(&v, "model");
        assert!(s.starts_with("model") && s.chars().count() == 120, "{s}");
    }
}
