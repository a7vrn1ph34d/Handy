use anyhow::{anyhow, Result};
use chrono::{DateTime, Local, Utc};
use log::{debug, error, info, warn};
use rusqlite::{params, Connection, OptionalExtension};
use rusqlite_migration::{MigrationDefinitionError, Migrations, M};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::fs;
use std::path::PathBuf;
use tauri::AppHandle;
use tauri_specta::Event;

use crate::language_detection::{LanguageDecision, LanguageSource};

/// Database migrations for transcription history.
/// Each migration is applied in order. The library tracks which migrations
/// have been applied using SQLite's user_version pragma.
///
/// Note: For users upgrading from tauri-plugin-sql, migrate_from_tauri_plugin_sql()
/// converts the old _sqlx_migrations table tracking to the user_version pragma,
/// ensuring migrations don't re-run on existing databases.
static MIGRATIONS: &[M] = &[
    M::up(
        "CREATE TABLE IF NOT EXISTS transcription_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_name TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            saved BOOLEAN NOT NULL DEFAULT 0,
            title TEXT NOT NULL,
            transcription_text TEXT NOT NULL
        );",
    ),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_processed_text TEXT;"),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_process_prompt TEXT;"),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_process_requested BOOLEAN NOT NULL DEFAULT 0;"),
];

/// Nullable columns added outside [`MIGRATIONS`]; see
/// [`HistoryManager::apply_migrations`].
// `corrected_text` (fork): what the user says was really said.
const ADDED_COLUMNS: &[&str] = &[
    "source_name",
    "language",
    "language_source",
    "corrected_text",
];

/// Every column a [`HistoryEntry`] is read from.
const ENTRY_COLUMNS: &str = "id, file_name, timestamp, saved, title, transcription_text, \
    post_processed_text, post_process_prompt, post_process_requested, source_name, language, \
    language_source, corrected_text";

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct PaginatedHistory {
    pub entries: Vec<HistoryEntry>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
#[serde(tag = "action")]
pub enum HistoryUpdatePayload {
    #[serde(rename = "added")]
    Added { entry: HistoryEntry },
    #[serde(rename = "updated")]
    Updated { entry: HistoryEntry },
    #[serde(rename = "deleted")]
    Deleted { id: i64 },
    #[serde(rename = "toggled")]
    Toggled { id: i64 },
}

/// Fork: how one dictation was made, stored in `dictation_meta` next to its
/// history entry, so models, settings and slow steps can be compared later
/// from real use. Times are milliseconds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DictationMeta {
    pub entry_id: i64,
    /// `local` or `online`.
    pub engine: String,
    /// The online provider id; `None` for local.
    pub provider: Option<String>,
    /// The local model id or the online model name.
    pub model: String,
    pub audio_ms: i64,
    /// From the end of the recording to the engine's text, Handy's own text
    /// clean-up included (and the punctuation fix, when it ran).
    pub stt_ms: i64,
    /// The engine's own text, before Handy cleaned it up, when known.
    pub raw_text: Option<String>,
    /// An LLM added punctuation (crate::punctuate).
    pub punctuated: bool,
    pub microphone: Option<String>,
    /// JSON: the settings that shape the result (language, custom words, ...).
    pub context: Option<String>,
    /// Why the transcription failed, for failed ones.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct HistoryEntry {
    pub id: i64,
    pub file_name: String,
    pub timestamp: i64,
    pub saved: bool,
    pub title: String,
    pub transcription_text: String,
    pub post_processed_text: Option<String>,
    pub post_process_prompt: Option<String>,
    pub post_process_requested: bool,
    /// The name of the file this entry was transcribed from; `None` for a
    /// dictation.
    pub source_name: Option<String>,
    /// The language it was transcribed in, when known.
    pub language: Option<String>,
    /// How that language was chosen; `None` before it was recorded.
    pub language_source: Option<LanguageSource>,
    /// Fork: the user's correction of the text, i.e. what was really said;
    /// `None` until corrected.
    pub corrected_text: Option<String>,
}

pub struct HistoryManager {
    app_handle: AppHandle,
    recordings_dir: PathBuf,
    db_path: PathBuf,
}

/// A transcription's language as its two columns.
fn split_language(language: Option<LanguageDecision>) -> (Option<String>, Option<LanguageSource>) {
    match language {
        Some(decision) => (decision.language, Some(decision.source)),
        None => (None, None),
    }
}

impl HistoryManager {
    pub fn new(app_handle: &AppHandle) -> Result<Self> {
        // Create recordings directory in app data dir
        let app_data_dir = crate::portable::app_data_dir(app_handle)?;
        let recordings_dir = app_data_dir.join("recordings");
        let db_path = app_data_dir.join("history.db");

        // Ensure recordings directory exists
        if !recordings_dir.exists() {
            fs::create_dir_all(&recordings_dir)?;
            debug!("Created recordings directory: {:?}", recordings_dir);
        }

        let manager = Self {
            app_handle: app_handle.clone(),
            recordings_dir,
            db_path,
        };

        // Initialize database and run migrations synchronously
        manager.init_database()?;

        Ok(manager)
    }

    fn init_database(&self) -> Result<()> {
        info!("Initializing database at {:?}", self.db_path);

        let mut conn = Connection::open(&self.db_path)?;

        // Handle migration from tauri-plugin-sql to rusqlite_migration
        // tauri-plugin-sql used _sqlx_migrations table, rusqlite_migration uses user_version pragma
        self.migrate_from_tauri_plugin_sql(&conn)?;

        // Validate migrations in debug builds
        #[cfg(debug_assertions)]
        Migrations::new(MIGRATIONS.to_vec())
            .validate()
            .expect("Invalid migrations");

        // Get current version before migration
        let version_before: i32 =
            conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        debug!("Database version before migration: {}", version_before);

        Self::apply_migrations(&mut conn)?;

        // Get version after migration
        let version_after: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version_after > version_before {
            info!(
                "Database migrated from version {} to {}",
                version_before, version_after
            );
        } else {
            debug!("Database already at latest version {}", version_after);
        }

        Ok(())
    }

    /// Bring the schema up to date. A newer Handy's database opens as is:
    /// migrations only add columns, and every query names its columns.
    fn apply_migrations(conn: &mut Connection) -> Result<()> {
        match Migrations::new(MIGRATIONS.to_vec()).to_latest(conn) {
            Err(rusqlite_migration::Error::MigrationDefinition(
                MigrationDefinitionError::DatabaseTooFarAhead,
            )) => {
                warn!("history.db is from a newer version of Handy; opening it without migrating")
            }
            other => other?,
        }

        // Not a migration: a higher user_version makes released builds refuse
        // the database, while an extra nullable column is invisible to them.
        for column in ADDED_COLUMNS {
            if !Self::has_column(conn, column)? {
                conn.execute(
                    &format!("ALTER TABLE transcription_history ADD COLUMN {column} TEXT"),
                    [],
                )?;
                info!("Added the {column} column to transcription history");
            }
        }

        // Fork: correction pairs the user turned into a rule or word, or
        // dismissed, so they are no longer suggested. Also not a migration.
        conn.execute(
            "CREATE TABLE IF NOT EXISTS correction_decisions (
                wrong TEXT NOT NULL,
                right TEXT NOT NULL,
                decision TEXT NOT NULL,
                PRIMARY KEY (wrong, right)
            )",
            [],
        )?;

        // Fork: what the automatic review (crate::review) found, and which
        // entries it has read. Not migrations either.
        conn.execute(
            "CREATE TABLE IF NOT EXISTS review_issues (
                entry_id INTEGER NOT NULL,
                wrong TEXT NOT NULL,
                right TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                PRIMARY KEY (entry_id, wrong, right)
            )",
            [],
        )?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS reviewed_entries (entry_id INTEGER PRIMARY KEY)",
            [],
        )?;
        // Fork: how each dictation was made, for comparing models and finding
        // slow steps later (see DictationMeta). Not a migration either.
        conn.execute(
            "CREATE TABLE IF NOT EXISTS dictation_meta (
                entry_id INTEGER PRIMARY KEY,
                app_version TEXT NOT NULL,
                engine TEXT NOT NULL,
                provider TEXT,
                model TEXT NOT NULL,
                audio_ms INTEGER NOT NULL,
                stt_ms INTEGER NOT NULL,
                raw_text TEXT,
                punctuated INTEGER NOT NULL DEFAULT 0,
                microphone TEXT,
                context TEXT,
                error TEXT,
                paste_ms INTEGER,
                total_ms INTEGER,
                target_app TEXT,
                paste_outcome TEXT
            )",
            [],
        )?;

        Ok(())
    }

    fn has_column(conn: &Connection, name: &str) -> Result<bool> {
        Ok(conn.query_row(
            "SELECT COUNT(*) > 0 FROM pragma_table_info('transcription_history') WHERE name = ?1",
            [name],
            |row| row.get(0),
        )?)
    }

    /// Migrate from tauri-plugin-sql's migration tracking to rusqlite_migration's.
    /// tauri-plugin-sql used a _sqlx_migrations table, while rusqlite_migration uses
    /// SQLite's user_version pragma. This function checks if the old system was in use
    /// and sets the user_version accordingly so migrations don't re-run.
    fn migrate_from_tauri_plugin_sql(&self, conn: &Connection) -> Result<()> {
        // Check if the old _sqlx_migrations table exists
        let has_sqlx_migrations: bool = conn
            .query_row(
                "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='_sqlx_migrations'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(false);

        if !has_sqlx_migrations {
            return Ok(());
        }

        // Check current user_version
        let current_version: i32 =
            conn.pragma_query_value(None, "user_version", |row| row.get(0))?;

        if current_version > 0 {
            // Already migrated to rusqlite_migration system
            return Ok(());
        }

        // Get the highest version from the old migrations table
        let old_version: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        if old_version > 0 {
            info!(
                "Migrating from tauri-plugin-sql (version {}) to rusqlite_migration",
                old_version
            );

            // Set user_version to match the old migration state
            conn.pragma_update(None, "user_version", old_version)?;

            // Optionally drop the old migrations table (keeping it doesn't hurt)
            // conn.execute("DROP TABLE IF EXISTS _sqlx_migrations", [])?;

            info!(
                "Migration tracking converted: user_version set to {}",
                old_version
            );
        }

        Ok(())
    }

    fn get_connection(&self) -> Result<Connection> {
        Ok(Connection::open(&self.db_path)?)
    }

    fn map_history_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
        Ok(HistoryEntry {
            id: row.get("id")?,
            file_name: row.get("file_name")?,
            timestamp: row.get("timestamp")?,
            saved: row.get("saved")?,
            title: row.get("title")?,
            transcription_text: row.get("transcription_text")?,
            post_processed_text: row.get("post_processed_text")?,
            post_process_prompt: row.get("post_process_prompt")?,
            post_process_requested: row.get("post_process_requested")?,
            source_name: row.get("source_name")?,
            language: row.get("language")?,
            language_source: row
                .get::<_, Option<String>>("language_source")?
                .as_deref()
                .and_then(LanguageSource::parse),
            corrected_text: row.get("corrected_text")?,
        })
    }

    pub fn recordings_dir(&self) -> &std::path::Path {
        &self.recordings_dir
    }

    /// Save a new history entry to the database.
    /// The WAV file should already have been written to the recordings directory.
    pub fn save_entry(
        &self,
        file_name: String,
        transcription_text: String,
        post_process_requested: bool,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
        language: Option<LanguageDecision>,
    ) -> Result<HistoryEntry> {
        let (language, language_source) = split_language(language);
        let entry = self.insert_entry(HistoryEntry {
            id: 0,
            file_name,
            timestamp: Utc::now().timestamp(),
            saved: false,
            title: String::new(),
            transcription_text,
            post_processed_text,
            post_process_prompt,
            post_process_requested,
            source_name: None,
            language,
            language_source,
            corrected_text: None,
        })?;

        self.cleanup_old_entries()?;

        // Fork: let the automatic review read it with the dictations around it.
        if !entry.transcription_text.trim().is_empty() {
            crate::review::schedule(&self.app_handle);
        }

        Ok(entry)
    }

    /// Save the entry for a file whose audio is already at `file_name`.
    /// Retention never removes it (only deleting it does); never
    /// post-processed.
    pub fn save_file_entry(&self, file_name: String, source_name: String) -> Result<HistoryEntry> {
        self.insert_entry(HistoryEntry {
            id: 0,
            file_name,
            timestamp: Utc::now().timestamp(),
            saved: false,
            title: String::new(),
            transcription_text: String::new(),
            post_processed_text: None,
            post_process_prompt: None,
            post_process_requested: false,
            source_name: Some(source_name),
            language: None,
            language_source: None,
            corrected_text: None,
        })
    }

    /// Insert `entry`, filling in its id and title, and announce it.
    fn insert_entry(&self, mut entry: HistoryEntry) -> Result<HistoryEntry> {
        entry.title = self.format_timestamp_title(entry.timestamp);

        let conn = self.get_connection()?;
        conn.execute(
            "INSERT INTO transcription_history (
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested,
                source_name,
                language,
                language_source
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                &entry.file_name,
                entry.timestamp,
                entry.saved,
                &entry.title,
                &entry.transcription_text,
                &entry.post_processed_text,
                &entry.post_process_prompt,
                entry.post_process_requested,
                &entry.source_name,
                &entry.language,
                entry.language_source.map(LanguageSource::as_str),
            ],
        )?;
        entry.id = conn.last_insert_rowid();

        debug!("Saved history entry with id {}", entry.id);

        // Emit typed event for real-time frontend updates
        if let Err(e) = (HistoryUpdatePayload::Added {
            entry: entry.clone(),
        })
        .emit(&self.app_handle)
        {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(entry)
    }

    /// Update an existing history entry with new transcription results (used by retry).
    pub fn update_transcription(
        &self,
        id: i64,
        transcription_text: String,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
        language: Option<LanguageDecision>,
    ) -> Result<HistoryEntry> {
        let (language, language_source) = split_language(language);
        let conn = self.get_connection()?;
        let updated = conn.execute(
            "UPDATE transcription_history
             SET transcription_text = ?1,
                 post_processed_text = ?2,
                 post_process_prompt = ?3,
                 language = ?4,
                 language_source = ?5
             WHERE id = ?6",
            params![
                transcription_text,
                post_processed_text,
                post_process_prompt,
                language,
                language_source.map(LanguageSource::as_str),
                id
            ],
        )?;

        if updated == 0 {
            return Err(anyhow!("History entry {} not found", id));
        }
        // Fork: the new text has not been reviewed.
        conn.execute(
            "DELETE FROM review_issues WHERE entry_id = ?1 AND status = 'pending'",
            params![id],
        )?;
        conn.execute(
            "DELETE FROM reviewed_entries WHERE entry_id = ?1",
            params![id],
        )?;

        let entry = conn.query_row(
            &format!("SELECT {ENTRY_COLUMNS} FROM transcription_history WHERE id = ?1"),
            params![id],
            Self::map_history_entry,
        )?;

        debug!("Updated transcription for history entry {}", id);

        if let Err(e) = (HistoryUpdatePayload::Updated {
            entry: entry.clone(),
        })
        .emit(&self.app_handle)
        {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(entry)
    }

    /// Fork: stores the user's correction of an entry (what was really
    /// said). An empty or unchanged text clears it.
    pub fn save_correction(&self, id: i64, text: &str) -> Result<HistoryEntry> {
        let conn = self.get_connection()?;
        let current = conn.query_row(
            &format!("SELECT {ENTRY_COLUMNS} FROM transcription_history WHERE id = ?1"),
            params![id],
            Self::map_history_entry,
        )?;
        let shown = current
            .post_processed_text
            .as_deref()
            .unwrap_or(&current.transcription_text);
        let text = text.trim();
        let corrected = (!text.is_empty() && text != shown.trim()).then_some(text);
        conn.execute(
            "UPDATE transcription_history SET corrected_text = ?1 WHERE id = ?2",
            params![corrected, id],
        )?;
        let entry = conn.query_row(
            &format!("SELECT {ENTRY_COLUMNS} FROM transcription_history WHERE id = ?1"),
            params![id],
            Self::map_history_entry,
        )?;
        debug!("Saved correction for history entry {}", id);
        if let Err(e) = (HistoryUpdatePayload::Updated {
            entry: entry.clone(),
        })
        .emit(&self.app_handle)
        {
            error!("Failed to emit history-updated event: {}", e);
        }
        Ok(entry)
    }

    /// Fork: misrecognitions found in every corrected entry, most frequent
    /// first, minus those already decided on.
    pub fn correction_suggestions(&self) -> Result<Vec<crate::corrections::CorrectionSuggestion>> {
        let conn = self.get_connection()?;
        let mut stmt = conn.prepare(
            "SELECT COALESCE(post_processed_text, transcription_text), corrected_text
             FROM transcription_history WHERE corrected_text IS NOT NULL",
        )?;
        let texts: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut stmt = conn.prepare("SELECT wrong, right FROM correction_decisions")?;
        let decided: std::collections::HashSet<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(crate::corrections::suggestions(
            texts.iter().map(|(a, b)| (a.as_str(), b.as_str())),
            &decided,
        ))
    }

    /// Fork: records what the user did with a suggestion ("rule", "word" or
    /// "dismissed"), so it is not suggested again.
    pub fn decide_correction(&self, wrong: &str, right: &str, decision: &str) -> Result<()> {
        let conn = self.get_connection()?;
        conn.execute(
            "INSERT INTO correction_decisions (wrong, right, decision) VALUES (?1, ?2, ?3)
             ON CONFLICT (wrong, right) DO UPDATE SET decision = excluded.decision",
            params![wrong, right, decision],
        )?;
        Ok(())
    }

    /// Fork: the latest `limit` dictations with text (since `since`, a Unix
    /// time, when given), oldest first, as the automatic review reads them.
    pub fn review_texts(
        &self,
        since: Option<i64>,
        limit: usize,
    ) -> Result<Vec<crate::review::ReviewText>> {
        let conn = self.get_connection()?;
        Self::review_texts_with_conn(&conn, since, limit)
    }

    fn review_texts_with_conn(
        conn: &Connection,
        since: Option<i64>,
        limit: usize,
    ) -> Result<Vec<crate::review::ReviewText>> {
        let mut stmt = conn.prepare(
            "SELECT id, timestamp,
                    COALESCE(corrected_text, post_processed_text, transcription_text),
                    corrected_text IS NOT NULL,
                    id IN (SELECT entry_id FROM reviewed_entries)
             FROM transcription_history
             WHERE transcription_text != '' AND source_name IS NULL AND timestamp >= ?1
             ORDER BY timestamp DESC, id DESC
             LIMIT ?2",
        )?;
        let mut texts = stmt
            .query_map(params![since.unwrap_or(i64::MIN), limit as i64], |row| {
                Ok(crate::review::ReviewText {
                    id: row.get(0)?,
                    timestamp: row.get(1)?,
                    text: row.get(2)?,
                    corrected: row.get(3)?,
                    reviewed: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        texts.reverse();
        Ok(texts)
    }

    /// Fork: stores issues the review found; one already known (pending,
    /// accepted or dismissed) is not added again. Returns how many are new.
    pub fn add_review_issues(&self, issues: &[crate::review::ReviewIssue]) -> Result<usize> {
        let conn = self.get_connection()?;
        let mut added = 0;
        let mut touched = std::collections::BTreeSet::new();
        for issue in issues {
            let n = conn.execute(
                "INSERT OR IGNORE INTO review_issues (entry_id, wrong, right) VALUES (?1, ?2, ?3)",
                params![issue.entry_id, issue.wrong, issue.right],
            )?;
            if n > 0 {
                added += n;
                touched.insert(issue.entry_id);
            }
        }
        // History reloads its issues on any update of an entry.
        for id in touched {
            if let Some(entry) = conn
                .query_row(
                    &format!("SELECT {ENTRY_COLUMNS} FROM transcription_history WHERE id = ?1"),
                    params![id],
                    Self::map_history_entry,
                )
                .optional()?
            {
                if let Err(e) = (HistoryUpdatePayload::Updated { entry }).emit(&self.app_handle) {
                    error!("Failed to emit history-updated event: {}", e);
                }
            }
        }
        Ok(added)
    }

    /// Fork: notes that the review has read these entries.
    /// Fork: record how a dictation was made, right after its entry is saved.
    pub fn save_dictation_meta(&self, meta: &DictationMeta) -> Result<()> {
        let conn = self.get_connection()?;
        Self::save_dictation_meta_with_conn(&conn, meta)
    }

    fn save_dictation_meta_with_conn(conn: &Connection, meta: &DictationMeta) -> Result<()> {
        conn.execute(
            "INSERT OR REPLACE INTO dictation_meta (entry_id, app_version, engine, provider,
                model, audio_ms, stt_ms, raw_text, punctuated, microphone, context, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                meta.entry_id,
                env!("CARGO_PKG_VERSION"),
                meta.engine,
                meta.provider,
                meta.model,
                meta.audio_ms,
                meta.stt_ms,
                meta.raw_text,
                meta.punctuated,
                meta.microphone,
                meta.context,
                meta.error,
            ],
        )?;
        Ok(())
    }

    /// Fork: add the paste to a dictation's record once it is done.
    pub fn record_paste(
        &self,
        entry_id: i64,
        paste_ms: i64,
        total_ms: i64,
        target_app: &str,
        outcome: &str,
    ) -> Result<()> {
        let conn = self.get_connection()?;
        conn.execute(
            "UPDATE dictation_meta SET paste_ms = ?2, total_ms = ?3, target_app = ?4,
                paste_outcome = ?5 WHERE entry_id = ?1",
            params![entry_id, paste_ms, total_ms, target_app, outcome],
        )?;
        Ok(())
    }

    pub fn mark_reviewed(&self, ids: &[i64]) -> Result<()> {
        let conn = self.get_connection()?;
        for id in ids {
            conn.execute(
                "INSERT OR IGNORE INTO reviewed_entries (entry_id) VALUES (?1)",
                params![id],
            )?;
        }
        Ok(())
    }

    /// Fork: issues waiting for the user, newest entry first; those whose
    /// `wrong` is no longer in the entry's text are left out.
    pub fn review_issues(&self) -> Result<Vec<crate::review::ReviewIssue>> {
        let conn = self.get_connection()?;
        Self::review_issues_with_conn(&conn)
    }

    fn review_issues_with_conn(conn: &Connection) -> Result<Vec<crate::review::ReviewIssue>> {
        let mut stmt = conn.prepare(
            "SELECT r.entry_id, r.wrong, r.right,
                    COALESCE(h.corrected_text, h.post_processed_text, h.transcription_text)
             FROM review_issues r JOIN transcription_history h ON h.id = r.entry_id
             WHERE r.status = 'pending'
             ORDER BY h.timestamp DESC, r.rowid",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    crate::review::ReviewIssue {
                        entry_id: row.get(0)?,
                        wrong: row.get(1)?,
                        right: row.get(2)?,
                    },
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter(|(issue, text)| text.contains(&issue.wrong))
            .map(|(issue, _)| issue)
            .collect())
    }

    /// Fork: the user accepted or dismissed an issue. Accepting replaces
    /// the first `wrong` in the entry's text with `right` and saves the
    /// result as the entry's correction.
    pub fn resolve_review_issue(
        &self,
        issue: &crate::review::ReviewIssue,
        accept: bool,
    ) -> Result<Option<HistoryEntry>> {
        let conn = self.get_connection()?;
        let corrected = if accept {
            let entry = conn.query_row(
                &format!("SELECT {ENTRY_COLUMNS} FROM transcription_history WHERE id = ?1"),
                params![issue.entry_id],
                Self::map_history_entry,
            )?;
            let text = entry
                .corrected_text
                .clone()
                .or(entry.post_processed_text.clone())
                .unwrap_or(entry.transcription_text.clone());
            if !text.contains(&issue.wrong) {
                return Err(anyhow!("The entry no longer contains '{}'", issue.wrong));
            }
            Some(text.replacen(&issue.wrong, &issue.right, 1))
        } else {
            None
        };
        conn.execute(
            "UPDATE review_issues SET status = ?1 WHERE entry_id = ?2 AND wrong = ?3 AND right = ?4",
            params![
                if accept { "accepted" } else { "dismissed" },
                issue.entry_id,
                issue.wrong,
                issue.right
            ],
        )?;
        match corrected {
            Some(text) => Ok(Some(self.save_correction(issue.entry_id, &text)?)),
            None => Ok(None),
        }
    }

    pub fn cleanup_old_entries(&self) -> Result<()> {
        // Fork: recordings are kept by total size only (Settings → Advanced →
        // History), whatever retention mode an older settings file holds.
        let gb = crate::settings::get_recording_size_limit_gb(&self.app_handle);
        self.cleanup_by_size(u64::from(gb.max(1)) * 1_000_000_000)?;
        // Fork: review results of entries that are gone.
        let conn = self.get_connection()?;
        conn.execute(
            "DELETE FROM review_issues WHERE entry_id NOT IN (SELECT id FROM transcription_history)",
            [],
        )?;
        conn.execute(
            "DELETE FROM reviewed_entries WHERE entry_id NOT IN (SELECT id FROM transcription_history)",
            [],
        )?;
        conn.execute(
            "DELETE FROM dictation_meta WHERE entry_id NOT IN (SELECT id FROM transcription_history)",
            [],
        )?;
        Ok(())
    }

    /// Upstream's retention modes; unused while the fork keeps by size only.
    #[allow(dead_code)]
    fn cleanup_by_retention_mode(&self) -> Result<()> {
        let retention_period = crate::settings::get_recording_retention_period(&self.app_handle);

        match retention_period {
            crate::settings::RecordingRetentionPeriod::Never => {
                // Don't delete anything
                Ok(())
            }
            crate::settings::RecordingRetentionPeriod::PreserveLimit => {
                // Use the old count-based logic with history_limit
                let limit = crate::settings::get_history_limit(&self.app_handle);
                self.cleanup_by_count(limit)
            }
            crate::settings::RecordingRetentionPeriod::SizeLimit => {
                let gb = crate::settings::get_recording_size_limit_gb(&self.app_handle);
                self.cleanup_by_size(u64::from(gb) * 1_000_000_000)
            }
            _ => {
                // Use time-based logic
                self.cleanup_by_time(retention_period)
            }
        }
    }

    fn delete_entries_and_files(&self, entries: &[(i64, String)]) -> Result<usize> {
        if entries.is_empty() {
            return Ok(0);
        }

        let conn = self.get_connection()?;
        let mut deleted_count = 0;

        for (id, file_name) in entries {
            // Delete database entry
            conn.execute(
                "DELETE FROM transcription_history WHERE id = ?1",
                params![id],
            )?;

            // Delete WAV file
            let file_path = self.recordings_dir.join(file_name);
            if file_path.exists() {
                if let Err(e) = fs::remove_file(&file_path) {
                    error!("Failed to delete WAV file {}: {}", file_name, e);
                } else {
                    debug!("Deleted old WAV file: {}", file_name);
                    deleted_count += 1;
                }
            }
        }

        Ok(deleted_count)
    }

    fn cleanup_by_count(&self, limit: usize) -> Result<()> {
        let conn = self.get_connection()?;

        // Unsaved dictations, newest first. Transcribed files are only ever
        // deleted explicitly, and don't count toward the limit.
        let mut stmt = conn.prepare(
            "SELECT id, file_name FROM transcription_history WHERE saved = 0 AND source_name IS NULL ORDER BY timestamp DESC"
        )?;

        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>("id")?, row.get::<_, String>("file_name")?))
        })?;

        let mut entries: Vec<(i64, String)> = Vec::new();
        for row in rows {
            entries.push(row?);
        }

        if entries.len() > limit {
            let entries_to_delete = &entries[limit..];
            let deleted_count = self.delete_entries_and_files(entries_to_delete)?;

            if deleted_count > 0 {
                debug!("Cleaned up {} old history entries by count", deleted_count);
            }
        }

        Ok(())
    }

    /// Keeps the newest dictations whose recordings fit in `limit_bytes`
    /// together and deletes the rest (entry and file). Like the count limit,
    /// saved entries and transcribed files are neither counted nor deleted.
    fn cleanup_by_size(&self, limit_bytes: u64) -> Result<()> {
        let conn = self.get_connection()?;
        let mut stmt = conn.prepare(
            "SELECT id, file_name FROM transcription_history WHERE saved = 0 AND source_name IS NULL ORDER BY timestamp DESC"
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>("id")?, row.get::<_, String>("file_name")?))
        })?;
        let mut entries: Vec<(i64, String)> = Vec::new();
        for row in rows {
            entries.push(row?);
        }

        let sizes: Vec<u64> = entries
            .iter()
            .map(|(_, f)| {
                fs::metadata(self.recordings_dir.join(f))
                    .map(|m| m.len())
                    .unwrap_or(0)
            })
            .collect();
        let keep = newest_within_size(&sizes, limit_bytes);
        if keep < entries.len() {
            let deleted_count = self.delete_entries_and_files(&entries[keep..])?;
            if deleted_count > 0 {
                debug!(
                    "Cleaned up {} old history entries to stay under {} bytes",
                    deleted_count, limit_bytes
                );
            }
        }
        Ok(())
    }

    fn cleanup_by_time(
        &self,
        retention_period: crate::settings::RecordingRetentionPeriod,
    ) -> Result<()> {
        let conn = self.get_connection()?;

        // Calculate cutoff timestamp (current time minus retention period)
        let now = Utc::now().timestamp();
        let cutoff_timestamp = match retention_period {
            crate::settings::RecordingRetentionPeriod::Days3 => now - (3 * 24 * 60 * 60), // 3 days in seconds
            crate::settings::RecordingRetentionPeriod::Weeks2 => now - (2 * 7 * 24 * 60 * 60), // 2 weeks in seconds
            crate::settings::RecordingRetentionPeriod::Months3 => now - (3 * 30 * 24 * 60 * 60), // 3 months in seconds (approximate)
            _ => unreachable!("Should not reach here"),
        };

        // Unsaved dictations older than the cutoff; transcribed files are only
        // ever deleted explicitly.
        let mut stmt = conn.prepare(
            "SELECT id, file_name FROM transcription_history WHERE saved = 0 AND source_name IS NULL AND timestamp < ?1",
        )?;

        let rows = stmt.query_map(params![cutoff_timestamp], |row| {
            Ok((row.get::<_, i64>("id")?, row.get::<_, String>("file_name")?))
        })?;

        let mut entries_to_delete: Vec<(i64, String)> = Vec::new();
        for row in rows {
            entries_to_delete.push(row?);
        }

        let deleted_count = self.delete_entries_and_files(&entries_to_delete)?;

        if deleted_count > 0 {
            debug!(
                "Cleaned up {} old history entries based on retention period",
                deleted_count
            );
        }

        Ok(())
    }

    pub async fn get_history_entries(
        &self,
        cursor: Option<i64>,
        limit: Option<usize>,
    ) -> Result<PaginatedHistory> {
        let conn = self.get_connection()?;
        let limit = limit.map(|l| l.min(100));

        let mut entries: Vec<HistoryEntry> = match (cursor, limit) {
            (Some(cursor_id), Some(lim)) => {
                let fetch_count = (lim + 1) as i64;
                let mut stmt = conn.prepare(&format!(
                    "SELECT {ENTRY_COLUMNS}
                     FROM transcription_history
                     WHERE id < ?1
                     ORDER BY id DESC
                     LIMIT ?2"
                ))?;
                let result = stmt
                    .query_map(params![cursor_id, fetch_count], Self::map_history_entry)?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                result
            }
            (None, Some(lim)) => {
                let fetch_count = (lim + 1) as i64;
                let mut stmt = conn.prepare(&format!(
                    "SELECT {ENTRY_COLUMNS}
                     FROM transcription_history
                     ORDER BY id DESC
                     LIMIT ?1"
                ))?;
                let result = stmt
                    .query_map(params![fetch_count], Self::map_history_entry)?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                result
            }
            (_, None) => {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {ENTRY_COLUMNS}
                     FROM transcription_history
                     ORDER BY id DESC"
                ))?;
                let result = stmt
                    .query_map([], Self::map_history_entry)?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                result
            }
        };

        let has_more = limit.is_some_and(|lim| entries.len() > lim);
        if has_more {
            entries.pop();
        }

        Ok(PaginatedHistory { entries, has_more })
    }

    #[cfg(test)]
    fn get_latest_entry_with_conn(conn: &Connection) -> Result<Option<HistoryEntry>> {
        let mut stmt = conn.prepare(&format!(
            "SELECT {ENTRY_COLUMNS}
             FROM transcription_history
             ORDER BY timestamp DESC
             LIMIT 1"
        ))?;

        let entry = stmt.query_row([], Self::map_history_entry).optional()?;
        Ok(entry)
    }

    /// Get the latest dictation with non-empty transcription text. Files are
    /// left out: a long file's transcript is never the "last transcript".
    pub fn get_latest_completed_entry(&self) -> Result<Option<HistoryEntry>> {
        let conn = self.get_connection()?;
        Self::get_latest_completed_entry_with_conn(&conn)
    }

    fn get_latest_completed_entry_with_conn(conn: &Connection) -> Result<Option<HistoryEntry>> {
        let mut stmt = conn.prepare(&format!(
            "SELECT {ENTRY_COLUMNS}
             FROM transcription_history
             WHERE transcription_text != '' AND source_name IS NULL
             ORDER BY timestamp DESC
             LIMIT 1"
        ))?;

        let entry = stmt.query_row([], Self::map_history_entry).optional()?;
        Ok(entry)
    }

    pub async fn toggle_saved_status(&self, id: i64) -> Result<()> {
        let conn = self.get_connection()?;

        // Get current saved status
        let current_saved: bool = conn.query_row(
            "SELECT saved FROM transcription_history WHERE id = ?1",
            params![id],
            |row| row.get("saved"),
        )?;

        let new_saved = !current_saved;

        conn.execute(
            "UPDATE transcription_history SET saved = ?1 WHERE id = ?2",
            params![new_saved, id],
        )?;

        debug!("Toggled saved status for entry {}: {}", id, new_saved);

        // Emit history updated event
        if let Err(e) = (HistoryUpdatePayload::Toggled { id }).emit(&self.app_handle) {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(())
    }

    pub fn get_audio_file_path(&self, file_name: &str) -> PathBuf {
        self.recordings_dir.join(file_name)
    }

    pub async fn get_entry_by_id(&self, id: i64) -> Result<Option<HistoryEntry>> {
        let conn = self.get_connection()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {ENTRY_COLUMNS}
             FROM transcription_history
             WHERE id = ?1"
        ))?;

        let entry = stmt.query_row([id], Self::map_history_entry).optional()?;

        Ok(entry)
    }

    pub async fn delete_entry(&self, id: i64) -> Result<()> {
        let conn = self.get_connection()?;

        // Get the entry to find the file name
        if let Some(entry) = self.get_entry_by_id(id).await? {
            // Delete the audio file first
            let file_path = self.get_audio_file_path(&entry.file_name);
            if file_path.exists() {
                if let Err(e) = fs::remove_file(&file_path) {
                    error!("Failed to delete audio file {}: {}", entry.file_name, e);
                    // Continue with database deletion even if file deletion fails
                }
            }
        }

        // Delete from database
        conn.execute(
            "DELETE FROM transcription_history WHERE id = ?1",
            params![id],
        )?;
        // Fork: its dictation record holds the model's raw text too.
        conn.execute(
            "DELETE FROM dictation_meta WHERE entry_id = ?1",
            params![id],
        )?;

        debug!("Deleted history entry with id: {}", id);

        // Emit history updated event
        if let Err(e) = (HistoryUpdatePayload::Deleted { id }).emit(&self.app_handle) {
            error!("Failed to emit history-updated event: {}", e);
        }

        Ok(())
    }

    fn format_timestamp_title(&self, timestamp: i64) -> String {
        if let Some(utc_datetime) = DateTime::from_timestamp(timestamp, 0) {
            // Convert UTC to local timezone
            let local_datetime = utc_datetime.with_timezone(&Local);
            local_datetime.format("%B %e, %Y - %l:%M%p").to_string()
        } else {
            format!("Recording {}", timestamp)
        }
    }
}

/// How many of `sizes` (newest first) fit in `limit` together: the newest
/// entries are kept until the next one would push the total past the limit.
fn newest_within_size(sizes: &[u64], limit: u64) -> usize {
    let mut total: u64 = 0;
    for (i, size) in sizes.iter().enumerate() {
        total = total.saturating_add(*size);
        if total > limit {
            return i;
        }
    }
    sizes.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{params, Connection};

    fn setup_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(
            "CREATE TABLE transcription_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_name TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                saved BOOLEAN NOT NULL DEFAULT 0,
                title TEXT NOT NULL,
                transcription_text TEXT NOT NULL,
                post_processed_text TEXT,
                post_process_prompt TEXT,
                post_process_requested BOOLEAN NOT NULL DEFAULT 0,
                source_name TEXT,
                language TEXT,
                language_source TEXT,
                corrected_text TEXT
            );",
        )
        .expect("create transcription_history table");
        conn
    }

    fn insert_entry(conn: &Connection, timestamp: i64, text: &str, post_processed: Option<&str>) {
        conn.execute(
            "INSERT INTO transcription_history (
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                format!("handy-{}.wav", timestamp),
                timestamp,
                false,
                format!("Recording {}", timestamp),
                text,
                post_processed,
                Option::<String>::None,
                false,
            ],
        )
        .expect("insert history entry");
    }

    fn user_version(conn: &Connection) -> i32 {
        conn.pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("read user_version")
    }

    #[test]
    fn size_limit_keeps_the_newest_that_fit() {
        use super::newest_within_size;
        // Newest first.
        assert_eq!(newest_within_size(&[3, 3, 3, 3], 10), 3);
        assert_eq!(
            newest_within_size(&[3, 3, 4], 10),
            3,
            "exactly at the limit stays"
        );
        assert_eq!(newest_within_size(&[], 10), 0);
        assert_eq!(
            newest_within_size(&[11, 1], 10),
            0,
            "an oversize newest goes too"
        );
        // A missing file counts as 0 bytes and never forces a deletion.
        assert_eq!(newest_within_size(&[0, 0, 5], 5), 3);
    }

    #[test]
    fn dictation_meta_is_saved_updated_and_pruned() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        HistoryManager::apply_migrations(&mut conn).expect("migrate");
        insert_entry(&conn, 100, "你好", None);
        let meta = DictationMeta {
            entry_id: 1,
            engine: "online".into(),
            provider: Some("groq".into()),
            model: "whisper-large-v3-turbo".into(),
            audio_ms: 3520,
            stt_ms: 230,
            raw_text: Some("你好".into()),
            punctuated: true,
            ..Default::default()
        };
        HistoryManager::save_dictation_meta_with_conn(&conn, &meta).unwrap();
        conn.execute(
            "UPDATE dictation_meta SET paste_ms = 103, target_app = 'x' WHERE entry_id = 1",
            [],
        )
        .unwrap();
        let (model, punctuated, paste): (String, bool, i64) = conn
            .query_row(
                "SELECT model, punctuated, paste_ms FROM dictation_meta WHERE entry_id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (model.as_str(), punctuated, paste),
            ("whisper-large-v3-turbo", true, 103)
        );
    }

    #[test]
    fn review_reads_recent_dictations_and_hides_stale_issues() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        HistoryManager::apply_migrations(&mut conn).expect("migrate");
        insert_entry(&conn, 100, "第一句", None);
        insert_entry(&conn, 200, "", None); // failed: no text
        insert_entry(&conn, 300, "大方星不错", None);
        insert_entry(&conn, 400, "原成识别", Some("原成识别。"));
        conn.execute(
            "UPDATE transcription_history SET source_name = 'a.wav' WHERE timestamp = 100",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE transcription_history SET corrected_text = '大模型不错' WHERE timestamp = 300",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO reviewed_entries (entry_id) VALUES (4)", [])
            .unwrap();

        let texts = HistoryManager::review_texts_with_conn(&conn, None, 10).unwrap();
        let summary: Vec<(i64, &str, bool, bool)> = texts
            .iter()
            .map(|t| (t.id, t.text.as_str(), t.corrected, t.reviewed))
            .collect();
        assert_eq!(
            summary,
            vec![
                (3, "大模型不错", true, false),
                (4, "原成识别。", false, true)
            ],
            "oldest first, files and empty entries left out"
        );
        let latest = HistoryManager::review_texts_with_conn(&conn, Some(350), 10).unwrap();
        assert_eq!(latest.len(), 1);
        assert_eq!(
            HistoryManager::review_texts_with_conn(&conn, None, 1).unwrap()[0].id,
            4,
            "the limit keeps the newest"
        );

        for (id, wrong, right, status) in [
            (4, "原成", "远程", "pending"),
            (3, "大方星", "大模型", "pending"), // already corrected away
            (4, "识别", "辨认", "dismissed"),
        ] {
            conn.execute(
                "INSERT INTO review_issues (entry_id, wrong, right, status) VALUES (?1, ?2, ?3, ?4)",
                params![id, wrong, right, status],
            )
            .unwrap();
        }
        let issues = HistoryManager::review_issues_with_conn(&conn).unwrap();
        assert_eq!(
            issues,
            vec![crate::review::ReviewIssue {
                entry_id: 4,
                wrong: "原成".into(),
                right: "远程".into()
            }]
        );
    }

    #[test]
    fn migrating_adds_columns_without_raising_the_version() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        HistoryManager::apply_migrations(&mut conn).expect("migrate");
        for column in ADDED_COLUMNS {
            assert!(HistoryManager::has_column(&conn, column).expect("read table info"));
        }
        assert_eq!(user_version(&conn), MIGRATIONS.len() as i32);

        // Opening it again changes nothing.
        HistoryManager::apply_migrations(&mut conn).expect("migrate again");
        assert_eq!(user_version(&conn), MIGRATIONS.len() as i32);
    }

    #[test]
    fn a_database_from_a_newer_handy_still_opens() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        HistoryManager::apply_migrations(&mut conn).expect("migrate");
        conn.execute(
            "ALTER TABLE transcription_history ADD COLUMN from_the_future TEXT",
            [],
        )
        .expect("add newer column");
        conn.pragma_update(None, "user_version", MIGRATIONS.len() as i32 + 3)
            .expect("set newer version");

        HistoryManager::apply_migrations(&mut conn).expect("open newer database");
        insert_entry(&conn, 100, "still works", None);
        let entry = HistoryManager::get_latest_entry_with_conn(&conn)
            .expect("fetch latest entry")
            .expect("entry exists");
        assert_eq!(entry.transcription_text, "still works");
    }

    #[test]
    fn reads_the_language_and_ignores_an_unknown_source() {
        let conn = setup_conn();
        let latest = |source: &str| {
            conn.execute(
                "INSERT INTO transcription_history (file_name, timestamp, title, transcription_text, language, language_source)
                 VALUES ('a.wav', (SELECT COUNT(*) FROM transcription_history), 'a', 'hallo', 'de', ?1)",
                [source],
            )
            .expect("insert entry");
            HistoryManager::get_latest_entry_with_conn(&conn)
                .unwrap()
                .unwrap()
        };
        let entry = latest("detected");
        assert_eq!(entry.language.as_deref(), Some("de"));
        assert_eq!(entry.language_source, Some(LanguageSource::Detected));
        assert_eq!(latest("from_the_future").language_source, None);
    }

    #[test]
    fn get_latest_entry_returns_none_when_empty() {
        let conn = setup_conn();
        let entry = HistoryManager::get_latest_entry_with_conn(&conn).expect("fetch latest entry");
        assert!(entry.is_none());
    }

    #[test]
    fn get_latest_entry_returns_newest_entry() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "first", None);
        insert_entry(&conn, 200, "second", Some("processed"));

        let entry = HistoryManager::get_latest_entry_with_conn(&conn)
            .expect("fetch latest entry")
            .expect("entry exists");

        assert_eq!(entry.timestamp, 200);
        assert_eq!(entry.transcription_text, "second");
        assert_eq!(entry.post_processed_text.as_deref(), Some("processed"));
    }

    #[test]
    fn get_latest_completed_entry_skips_empty_entries() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "completed", None);
        insert_entry(&conn, 200, "", None);

        let entry = HistoryManager::get_latest_completed_entry_with_conn(&conn)
            .expect("fetch latest completed entry")
            .expect("completed entry exists");

        assert_eq!(entry.timestamp, 100);
        assert_eq!(entry.transcription_text, "completed");
    }

    #[test]
    fn get_latest_completed_entry_skips_files() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "dictated", None);
        conn.execute(
            "INSERT INTO transcription_history (file_name, timestamp, saved, title, transcription_text, source_name)
             VALUES ('handy-file-1.wav', 200, 1, 'file', 'from a file', 'talk.mp3')",
            [],
        )
        .expect("insert file entry");

        let entry = HistoryManager::get_latest_completed_entry_with_conn(&conn)
            .expect("fetch latest completed entry")
            .expect("completed entry exists");

        assert_eq!(entry.transcription_text, "dictated");
    }
}
