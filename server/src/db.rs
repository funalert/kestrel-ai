use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::Path;

pub struct Db(pub Connection);

#[derive(Serialize)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub updated_at: i64,
}

#[derive(Serialize)]
pub struct Message {
    pub id: String,
    pub role: String,
    pub content: String,
    pub model: Option<String>,
    pub created_at: i64,
}

#[derive(Serialize, Clone)]
pub struct ModelConfig {
    pub name: String,
    pub visible: bool,
    pub display_name: Option<String>,
    pub is_default: bool,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS conversations (
                 id TEXT PRIMARY KEY,
                 user_id TEXT NOT NULL DEFAULT 'owner',
                 title TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS messages (
                 id TEXT PRIMARY KEY,
                 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                 role TEXT NOT NULL,
                 content TEXT NOT NULL,
                 model TEXT,
                 created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS messages_conv ON messages(conversation_id, created_at);
             CREATE TABLE IF NOT EXISTS admin (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 password_hash TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS devices (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 token_hash TEXT NOT NULL UNIQUE,
                 created_at INTEGER NOT NULL,
                 last_seen INTEGER NOT NULL,
                 revoked INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS passkeys (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 credential TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS models (
                 name TEXT PRIMARY KEY,
                 visible INTEGER NOT NULL DEFAULT 0,
                 display_name TEXT,
                 is_default INTEGER NOT NULL DEFAULT 0
             );",
        )?;
        // Added after the first release of the schema; ignore the error when it already exists.
        let _ = conn.execute("ALTER TABLE devices ADD COLUMN reauth_until INTEGER NOT NULL DEFAULT 0", []);
        Ok(Db(conn))
    }

    pub fn has_admin(&self) -> rusqlite::Result<bool> {
        self.0.query_row("SELECT COUNT(*) FROM admin", [], |r| r.get::<_, i64>(0)).map(|n| n > 0)
    }

    /// Returns false if an admin already exists.
    pub fn create_admin(&self, hash: &str) -> rusqlite::Result<bool> {
        let n = self.0.execute(
            "INSERT OR IGNORE INTO admin (id, password_hash, created_at) VALUES (1, ?1, ?2)",
            params![hash, now()],
        )?;
        Ok(n == 1)
    }

    pub fn admin_hash(&self) -> rusqlite::Result<Option<String>> {
        match self.0.query_row("SELECT password_hash FROM admin WHERE id = 1", [], |r| r.get(0)) {
            Ok(h) => Ok(Some(h)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Marks the device seen and returns its id, or None if the token is unknown or revoked.
    pub fn touch_device(&self, token_hash: &str) -> rusqlite::Result<Option<String>> {
        let id: Option<String> = match self.0.query_row(
            "SELECT id FROM devices WHERE token_hash = ?1 AND revoked = 0",
            [token_hash],
            |r| r.get(0),
        ) {
            Ok(id) => Some(id),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e),
        };
        if let Some(id) = &id {
            self.0.execute("UPDATE devices SET last_seen = ?1 WHERE id = ?2", params![now(), id])?;
        }
        Ok(id)
    }

    pub fn has_passkey(&self) -> rusqlite::Result<bool> {
        self.0.query_row("SELECT COUNT(*) FROM passkeys", [], |r| r.get::<_, i64>(0)).map(|n| n > 0)
    }

    pub fn set_reauth(&self, device: &str, until: i64) -> rusqlite::Result<()> {
        self.0.execute("UPDATE devices SET reauth_until = ?1 WHERE id = ?2", params![until, device])?;
        Ok(())
    }

    pub fn reauth_until(&self, device: &str) -> rusqlite::Result<i64> {
        self.0.query_row("SELECT reauth_until FROM devices WHERE id = ?1", [device], |r| r.get(0))
    }

    pub fn delete_conversation(&self, id: &str) -> rusqlite::Result<bool> {
        Ok(self.0.execute("DELETE FROM conversations WHERE id = ?1", [id])? > 0)
    }

    pub fn create_conversation(&self, title: &str) -> rusqlite::Result<Conversation> {
        let id = uuid::Uuid::new_v4().to_string();
        let t = now();
        self.0.execute(
            "INSERT INTO conversations (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![id, title, t],
        )?;
        Ok(Conversation { id, title: title.into(), updated_at: t })
    }

    pub fn list_conversations(&self) -> rusqlite::Result<Vec<Conversation>> {
        let mut st = self
            .0
            .prepare("SELECT id, title, updated_at FROM conversations ORDER BY updated_at DESC")?;
        let rows = st.query_map([], |r| {
            Ok(Conversation { id: r.get(0)?, title: r.get(1)?, updated_at: r.get(2)? })
        })?;
        rows.collect()
    }

    pub fn conversation_exists(&self, id: &str) -> rusqlite::Result<bool> {
        self.0
            .query_row("SELECT 1 FROM conversations WHERE id = ?1", [id], |_| Ok(()))
            .map(|_| true)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(false),
                e => Err(e),
            })
    }

    pub fn messages(&self, conv: &str) -> rusqlite::Result<Vec<Message>> {
        let mut st = self.0.prepare(
            "SELECT id, role, content, model, created_at FROM messages
             WHERE conversation_id = ?1 ORDER BY created_at, rowid",
        )?;
        let rows = st.query_map([conv], |r| {
            Ok(Message {
                id: r.get(0)?,
                role: r.get(1)?,
                content: r.get(2)?,
                model: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    pub fn add_message(
        &self,
        conv: &str,
        role: &str,
        content: &str,
        model: Option<&str>,
    ) -> rusqlite::Result<()> {
        let t = now();
        self.0.execute(
            "INSERT INTO messages (id, conversation_id, role, content, model, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![uuid::Uuid::new_v4().to_string(), conv, role, content, model, t],
        )?;
        self.0
            .execute("UPDATE conversations SET updated_at = ?1 WHERE id = ?2", params![t, conv])?;
        Ok(())
    }

    pub fn set_title(&self, conv: &str, title: &str) -> rusqlite::Result<()> {
        self.0
            .execute("UPDATE conversations SET title = ?1 WHERE id = ?2", params![title, conv])?;
        Ok(())
    }

    pub fn model_configs(&self) -> rusqlite::Result<Vec<ModelConfig>> {
        let mut st =
            self.0.prepare("SELECT name, visible, display_name, is_default FROM models")?;
        let rows = st.query_map([], |r| {
            Ok(ModelConfig {
                name: r.get(0)?,
                visible: r.get::<_, i64>(1)? != 0,
                display_name: r.get(2)?,
                is_default: r.get::<_, i64>(3)? != 0,
            })
        })?;
        rows.collect()
    }

    pub fn upsert_model(
        &mut self,
        name: &str,
        visible: Option<bool>,
        display_name: Option<Option<String>>,
        is_default: Option<bool>,
    ) -> rusqlite::Result<()> {
        let tx = self.0.transaction()?;
        tx.execute("INSERT OR IGNORE INTO models (name) VALUES (?1)", [name])?;
        if let Some(v) = visible {
            tx.execute("UPDATE models SET visible = ?1 WHERE name = ?2", params![v as i64, name])?;
        }
        if let Some(d) = display_name {
            tx.execute("UPDATE models SET display_name = ?1 WHERE name = ?2", params![d, name])?;
        }
        if let Some(true) = is_default {
            tx.execute("UPDATE models SET is_default = 0", [])?;
            tx.execute("UPDATE models SET is_default = 1 WHERE name = ?1", [name])?;
        } else if let Some(false) = is_default {
            tx.execute("UPDATE models SET is_default = 0 WHERE name = ?1", [name])?;
        }
        tx.commit()
    }
}
