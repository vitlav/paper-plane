//! The archive of deleted and edited messages.
//!
//! Telegram keeps neither the deleted messages nor the previous versions of
//! edited ones, and TDLib drops a message from its own database as soon as it
//! is deleted. To show them anyway, the archive keeps a copy of every message
//! the session sees, in an SQLite database next to the one of TDLib:
//!
//! - a snapshot of the message, updated with its newest content;
//! - the previous contents of the message, one per edit;
//! - the time the message was deleted, if it was.
//!
//! Only what the client saw is archived: a message sent and deleted while the
//! application was not running never reaches it. Messages of secret chats and
//! self-destructing or auto-deleting messages are never archived.
//!
//! The database is used from a worker thread, so that the disk never blocks
//! the main loop. Writes are queued and forgotten; reads are awaited. The
//! worker handles the requests in order, so a read sees every write queued
//! before it.

use std::cell::Cell;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

use rusqlite::params;
use rusqlite::Connection;
use rusqlite::OptionalExtension;

use crate::types::ChatId;
use crate::types::MessageId;

/// The version of the database schema, stored in `PRAGMA user_version`.
const SCHEMA_VERSION: i32 = 1;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS messages (
        chat_id INTEGER NOT NULL,
        message_id INTEGER NOT NULL,
        -- When the current content became the content of the message: the
        -- date of the message or of its last edit.
        content_since INTEGER NOT NULL,
        -- What tells versions of the content apart (see `fingerprint`).
        fingerprint TEXT NOT NULL,
        -- The TDLib message as JSON, with its newest content.
        message_json TEXT NOT NULL,
        -- When the message was seen last, for the retention.
        saved_at INTEGER NOT NULL,
        -- When the message was deleted, NULL while it is not.
        deleted_at INTEGER,
        PRIMARY KEY (chat_id, message_id)
    ) WITHOUT ROWID;

    CREATE INDEX IF NOT EXISTS deleted_messages
        ON messages (chat_id, message_id) WHERE deleted_at IS NOT NULL;

    CREATE TABLE IF NOT EXISTS edits (
        chat_id INTEGER NOT NULL,
        message_id INTEGER NOT NULL,
        -- When this content became the content of the message.
        content_since INTEGER NOT NULL,
        content_json TEXT NOT NULL,
        -- When the archive saw it replaced.
        replaced_at INTEGER NOT NULL
    );

    CREATE INDEX IF NOT EXISTS edits_of_message ON edits (chat_id, message_id);
";

/// A version of the content of a message.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MessageVersion {
    /// When the content became the content of the message, in seconds since
    /// the epoch.
    pub(crate) since: i64,
    pub(crate) content: tdlib::enums::MessageContent,
}

/// A deleted message, as kept by the archive.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DeletedMessage {
    pub(crate) message: tdlib::types::Message,
    /// When the message was deleted, in seconds since the epoch.
    pub(crate) deleted_at: i64,
}

/// The size of the archive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ArchiveStatistics {
    pub(crate) messages: u64,
    pub(crate) deleted_messages: u64,
    pub(crate) edits: u64,
    /// The size of the database on disk, in bytes.
    pub(crate) size: u64,
}

/// Whether a message may be archived: never the messages of secret chats, nor
/// messages that disappear by design (self-destructing or auto-deleting ones).
pub(crate) fn is_archivable(message: &tdlib::types::Message, is_secret_chat: bool) -> bool {
    !is_secret_chat
        && message.self_destruct_type.is_none()
        && message.auto_delete_in == 0.0
        && message.sending_state.is_none()
        && message.scheduling_state.is_none()
}

/// What tells two contents of a message apart as different versions: the
/// type of the content and its text or caption.
///
/// Other changes of the content are not edits: a link preview that is loaded
/// later, the votes of a poll or a live location that moves.
pub(crate) fn fingerprint(content: &tdlib::enums::MessageContent) -> String {
    let value = serde_json::to_value(content).unwrap_or_default();
    let type_ = value
        .get("@type")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    format!("{type_}\n{}", text_of(&value))
}

/// The text of a content of a message, or its caption; empty if it has
/// neither.
pub(crate) fn content_text(content: &tdlib::enums::MessageContent) -> String {
    text_of(&serde_json::to_value(content).unwrap_or_default()).to_owned()
}

fn text_of(value: &serde_json::Value) -> &str {
    ["text", "caption"]
        .iter()
        .find_map(|key| value.get(key)?.get("text")?.as_str())
        .unwrap_or_default()
}

/// The database of the archive, used synchronously.
///
/// [`MessageArchive`] runs it on its worker thread; tests use it directly.
pub(crate) struct Store {
    connection: Connection,
}

impl Store {
    /// Opens the database at `path`, creating it if needed.
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            // A missing directory makes the open fail below, with an error.
            let _ = std::fs::create_dir_all(parent);
        }
        Self::with_connection(Connection::open(path)?)
    }

    /// Opens a database that only lives in memory.
    pub(crate) fn open_in_memory() -> rusqlite::Result<Self> {
        Self::with_connection(Connection::open_in_memory()?)
    }

    fn with_connection(connection: Connection) -> rusqlite::Result<Self> {
        // WAL keeps the writes of the worker from blocking on fsync for every
        // transaction; losing the last writes on a crash is acceptable.
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;

        let version: i32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            log::warn!(
                "The message archive has the newer schema {version}, using it as version {SCHEMA_VERSION}"
            );
        }
        connection.execute_batch(SCHEMA)?;
        connection.pragma_update(None, "user_version", SCHEMA_VERSION)?;

        Ok(Self { connection })
    }

    /// Saves a message as it is now.
    ///
    /// If the archive already has the message with another content, the
    /// previous content becomes a version of its history: this also catches
    /// the edits made while the application was not running.
    pub(crate) fn save_message(
        &mut self,
        message: &tdlib::types::Message,
        now: i64,
    ) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        let new_fingerprint = fingerprint(&message.content);
        let content_since = if message.edit_date > 0 {
            message.edit_date
        } else {
            message.date
        } as i64;

        let old: Option<(String, String, i64)> = transaction
            .query_row(
                "SELECT fingerprint, message_json, content_since FROM messages
                 WHERE chat_id = ?1 AND message_id = ?2",
                params![message.chat_id, message.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;

        if let Some((old_fingerprint, old_json, old_since)) = old {
            if old_fingerprint != new_fingerprint {
                push_edit(
                    &transaction,
                    message.chat_id,
                    message.id,
                    &old_json,
                    old_since,
                    now,
                )?;
            }
        }

        transaction.execute(
            "INSERT INTO messages
                 (chat_id, message_id, content_since, fingerprint, message_json, saved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (chat_id, message_id) DO UPDATE SET
                 content_since = excluded.content_since,
                 fingerprint = excluded.fingerprint,
                 message_json = excluded.message_json,
                 saved_at = excluded.saved_at",
            params![
                message.chat_id,
                message.id,
                content_since,
                new_fingerprint,
                to_json(message),
                now
            ],
        )?;

        transaction.commit()
    }

    /// Replaces the content of an archived message, keeping the previous one
    /// as a version if it differs. Messages that are not archived are left
    /// alone.
    ///
    /// The new content counts from `now` until [`Store::set_edit_date`] sets
    /// the date of the edit, which TDLib sends right after the content.
    pub(crate) fn update_content(
        &mut self,
        chat_id: ChatId,
        message_id: MessageId,
        content: &tdlib::enums::MessageContent,
        now: i64,
    ) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;

        let old: Option<(String, String, i64)> = transaction
            .query_row(
                "SELECT fingerprint, message_json, content_since FROM messages
                 WHERE chat_id = ?1 AND message_id = ?2",
                params![chat_id, message_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;

        let Some((old_fingerprint, old_json, old_since)) = old else {
            return Ok(());
        };
        let Some(mut message) = from_json::<tdlib::types::Message>(&old_json) else {
            return Ok(());
        };

        let new_fingerprint = fingerprint(content);
        let is_edit = old_fingerprint != new_fingerprint;
        if is_edit {
            push_edit(&transaction, chat_id, message_id, &old_json, old_since, now)?;
        }

        message.content = content.clone();
        transaction.execute(
            "UPDATE messages SET fingerprint = ?3, message_json = ?4, content_since = ?5
             WHERE chat_id = ?1 AND message_id = ?2",
            params![
                chat_id,
                message_id,
                new_fingerprint,
                to_json(&message),
                if is_edit { now } else { old_since }
            ],
        )?;

        transaction.commit()
    }

    /// Sets the date of the last edit of an archived message: the time from
    /// which its current content counts.
    pub(crate) fn set_edit_date(
        &mut self,
        chat_id: ChatId,
        message_id: MessageId,
        edit_date: i32,
    ) -> rusqlite::Result<()> {
        if edit_date <= 0 {
            return Ok(());
        }
        let json: Option<String> = self
            .connection
            .query_row(
                "SELECT message_json FROM messages WHERE chat_id = ?1 AND message_id = ?2",
                params![chat_id, message_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(mut message) = json.and_then(|json| from_json::<tdlib::types::Message>(&json))
        else {
            return Ok(());
        };
        message.edit_date = edit_date;
        self.connection.execute(
            "UPDATE messages SET content_since = ?3, message_json = ?4
             WHERE chat_id = ?1 AND message_id = ?2",
            params![chat_id, message_id, edit_date, to_json(&message)],
        )?;
        Ok(())
    }

    /// Marks messages as deleted. Messages that are not archived are left
    /// alone, and so is the time of a message that is already deleted.
    pub(crate) fn mark_deleted(
        &mut self,
        chat_id: ChatId,
        message_ids: &[MessageId],
        now: i64,
    ) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        for message_id in message_ids {
            transaction.execute(
                "UPDATE messages SET deleted_at = ?3
                 WHERE chat_id = ?1 AND message_id = ?2 AND deleted_at IS NULL",
                params![chat_id, message_id, now],
            )?;
        }
        transaction.commit()
    }

    /// Removes messages and their versions from the archive, e.g. the ones
    /// that the user deleted.
    pub(crate) fn forget(
        &mut self,
        chat_id: ChatId,
        message_ids: &[MessageId],
    ) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        for message_id in message_ids {
            transaction.execute(
                "DELETE FROM messages WHERE chat_id = ?1 AND message_id = ?2",
                params![chat_id, message_id],
            )?;
            transaction.execute(
                "DELETE FROM edits WHERE chat_id = ?1 AND message_id = ?2",
                params![chat_id, message_id],
            )?;
        }
        transaction.commit()
    }

    /// The deleted messages of a chat whose id is in `lower..=upper`, from the
    /// newest to the oldest, like the history of TDLib.
    pub(crate) fn deleted_messages(
        &self,
        chat_id: ChatId,
        lower: MessageId,
        upper: MessageId,
    ) -> rusqlite::Result<Vec<DeletedMessage>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT message_json, deleted_at FROM messages
             WHERE chat_id = ?1 AND message_id BETWEEN ?2 AND ?3 AND deleted_at IS NOT NULL
             ORDER BY message_id DESC",
        )?;
        let rows = statement.query_map(params![chat_id, lower, upper], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;

        let mut messages = Vec::new();
        for row in rows {
            let (json, deleted_at) = row?;
            if let Some(message) = from_json(&json) {
                messages.push(DeletedMessage {
                    message,
                    deleted_at,
                });
            }
        }
        Ok(messages)
    }

    /// The time an archived message was deleted, if it was.
    #[cfg(test)]
    pub(crate) fn deleted_at(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
    ) -> rusqlite::Result<Option<i64>> {
        Ok(self
            .connection
            .query_row(
                "SELECT deleted_at FROM messages WHERE chat_id = ?1 AND message_id = ?2",
                params![chat_id, message_id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten())
    }

    /// The versions of the content of a message, from the oldest to the
    /// current one. A message that was never edited has one version, a
    /// message that is not archived none.
    pub(crate) fn versions(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
    ) -> rusqlite::Result<Vec<MessageVersion>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT content_since, content_json FROM edits
             WHERE chat_id = ?1 AND message_id = ?2
             ORDER BY rowid",
        )?;
        let rows = statement.query_map(params![chat_id, message_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;

        let mut versions = Vec::new();
        for row in rows {
            let (since, json) = row?;
            if let Some(content) = from_json(&json) {
                versions.push(MessageVersion { since, content });
            }
        }

        let current: Option<(i64, String)> = self
            .connection
            .query_row(
                "SELECT content_since, message_json FROM messages
                 WHERE chat_id = ?1 AND message_id = ?2",
                params![chat_id, message_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((since, json)) = current {
            if let Some(message) = from_json::<tdlib::types::Message>(&json) {
                versions.push(MessageVersion {
                    since,
                    content: message.content,
                });
            }
        }

        Ok(versions)
    }

    /// Removes what is older than `cutoff`: the messages that were neither
    /// seen nor deleted since, with their versions.
    pub(crate) fn prune(&mut self, cutoff: i64) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "DELETE FROM messages WHERE max(saved_at, coalesce(deleted_at, 0)) < ?1",
            params![cutoff],
        )?;
        transaction.execute(
            "DELETE FROM edits WHERE NOT EXISTS (
                 SELECT 1 FROM messages
                 WHERE messages.chat_id = edits.chat_id
                     AND messages.message_id = edits.message_id
             )",
            [],
        )?;
        transaction.commit()
    }

    /// Removes everything from the archive.
    pub(crate) fn clear(&mut self) -> rusqlite::Result<()> {
        self.connection
            .execute_batch("DELETE FROM messages; DELETE FROM edits;")?;
        // Give the space back to the file system.
        self.connection.execute_batch("VACUUM;")
    }

    pub(crate) fn statistics(&self) -> rusqlite::Result<ArchiveStatistics> {
        let count = |sql: &str| -> rusqlite::Result<u64> {
            self.connection
                .query_row(sql, [], |row| row.get::<_, i64>(0))
                .map(|count| count as u64)
        };
        let page_count = count("PRAGMA page_count")?;
        let page_size = count("PRAGMA page_size")?;
        Ok(ArchiveStatistics {
            messages: count("SELECT count(*) FROM messages")?,
            deleted_messages: count("SELECT count(*) FROM messages WHERE deleted_at IS NOT NULL")?,
            edits: count("SELECT count(*) FROM edits")?,
            size: page_count * page_size,
        })
    }
}

/// Keeps the content of the message `json` as a previous version.
fn push_edit(
    transaction: &rusqlite::Transaction,
    chat_id: ChatId,
    message_id: MessageId,
    json: &str,
    since: i64,
    now: i64,
) -> rusqlite::Result<()> {
    let Some(message) = from_json::<tdlib::types::Message>(json) else {
        return Ok(());
    };
    transaction.execute(
        "INSERT INTO edits (chat_id, message_id, content_since, content_json, replaced_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![chat_id, message_id, since, to_json(&message.content), now],
    )?;
    Ok(())
}

fn to_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("TDLib objects serialize to JSON")
}

fn from_json<T: serde::de::DeserializeOwned>(json: &str) -> Option<T> {
    serde_json::from_str(json)
        .inspect_err(|e| log::warn!("Skipping an unreadable entry of the message archive: {e}"))
        .ok()
}

/// The current time, in seconds since the epoch.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

type Job = Box<dyn FnOnce(&mut Store) + Send>;

/// The archive of a session: a [`Store`] on a worker thread.
///
/// The archive does nothing while it is disabled (the `keep-deleted-messages`
/// setting): it neither saves messages nor returns any. Clones share the
/// worker and the switch; the worker stops once every clone is dropped.
#[derive(Clone, Debug)]
pub(crate) struct MessageArchive {
    jobs: mpsc::Sender<Job>,
    enabled: Rc<Cell<bool>>,
}

impl MessageArchive {
    /// Opens the archive at `path` on a new worker thread. If the database
    /// cannot be opened, the archive keeps working in memory, with a warning.
    pub(crate) fn open(path: PathBuf) -> Self {
        Self::spawn(move || {
            Store::open(&path).unwrap_or_else(|e| {
                log::warn!(
                    "Could not open the message archive {}, keeping it in memory: {e}",
                    path.display()
                );
                Store::open_in_memory().expect("an in-memory database")
            })
        })
    }

    /// An archive that only lives in memory.
    pub(crate) fn in_memory() -> Self {
        Self::spawn(|| Store::open_in_memory().expect("an in-memory database"))
    }

    fn spawn(open: impl FnOnce() -> Store + Send + 'static) -> Self {
        let (jobs, receiver) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("message-archive".to_owned())
            .spawn(move || {
                let mut store = open();
                // The thread ends when the archive is dropped.
                for job in receiver {
                    job(&mut store);
                }
            })
            .expect("the thread of the message archive can be started");

        Self {
            jobs,
            enabled: Rc::new(Cell::new(false)),
        }
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled.get()
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.enabled.set(enabled);
    }

    /// Queues a write. Errors are only logged: losing a write only loses
    /// what the archive could show.
    fn write(
        &self,
        what: &'static str,
        f: impl FnOnce(&mut Store) -> rusqlite::Result<()> + Send + 'static,
    ) {
        if !self.is_enabled() {
            return;
        }
        let _ = self.jobs.send(Box::new(move |store| {
            if let Err(e) = f(store) {
                log::warn!("Could not {what} in the message archive: {e}");
            }
        }));
    }

    /// Queues a read and waits for its result. A failed read returns the
    /// default value, with a warning.
    async fn read<T: Default + Send + 'static>(
        &self,
        what: &'static str,
        f: impl FnOnce(&mut Store) -> rusqlite::Result<T> + Send + 'static,
    ) -> T {
        let (sender, receiver) = async_channel::bounded(1);
        let sent = self.jobs.send(Box::new(move |store| {
            let result = f(store).unwrap_or_else(|e| {
                log::warn!("Could not {what} in the message archive: {e}");
                T::default()
            });
            let _ = sender.send_blocking(result);
        }));
        if sent.is_err() {
            return T::default();
        }
        receiver.recv().await.unwrap_or_default()
    }

    pub(crate) fn save_message(&self, message: tdlib::types::Message) {
        let now = now();
        self.write("save a message", move |store| {
            store.save_message(&message, now)
        });
    }

    pub(crate) fn update_content(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
        content: tdlib::enums::MessageContent,
    ) {
        let now = now();
        self.write("update a message", move |store| {
            store.update_content(chat_id, message_id, &content, now)
        });
    }

    pub(crate) fn set_edit_date(&self, chat_id: ChatId, message_id: MessageId, edit_date: i32) {
        self.write("set the date of an edit", move |store| {
            store.set_edit_date(chat_id, message_id, edit_date)
        });
    }

    pub(crate) fn mark_deleted(&self, chat_id: ChatId, message_ids: Vec<MessageId>) {
        let now = now();
        self.write("mark messages as deleted", move |store| {
            store.mark_deleted(chat_id, &message_ids, now)
        });
    }

    /// Removes messages from the archive. This works also while the archive
    /// is disabled, so that the user can always remove what it kept.
    pub(crate) fn forget(&self, chat_id: ChatId, message_ids: Vec<MessageId>) {
        let _ = self.jobs.send(Box::new(move |store| {
            if let Err(e) = store.forget(chat_id, &message_ids) {
                log::warn!("Could not remove messages from the message archive: {e}");
            }
        }));
    }

    pub(crate) async fn deleted_messages(
        &self,
        chat_id: ChatId,
        lower: MessageId,
        upper: MessageId,
    ) -> Vec<DeletedMessage> {
        if !self.is_enabled() || lower > upper {
            return Vec::new();
        }
        self.read("read the deleted messages", move |store| {
            store.deleted_messages(chat_id, lower, upper)
        })
        .await
    }

    pub(crate) async fn versions(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
    ) -> Vec<MessageVersion> {
        self.read("read the versions of a message", move |store| {
            store.versions(chat_id, message_id)
        })
        .await
    }

    /// Removes what was neither seen nor deleted in the last `days` days.
    pub(crate) fn prune(&self, days: u32) {
        if days == 0 {
            return;
        }
        let cutoff = now() - i64::from(days) * 24 * 60 * 60;
        let _ = self.jobs.send(Box::new(move |store| {
            if let Err(e) = store.prune(cutoff) {
                log::warn!("Could not prune the message archive: {e}");
            }
        }));
    }

    pub(crate) async fn clear(&self) {
        self.read("clear the archive", |store| store.clear()).await
    }

    pub(crate) async fn statistics(&self) -> ArchiveStatistics {
        self.read("count the archived messages", |store| store.statistics())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_support::*;

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn chat_message(id: MessageId, content: tdlib::enums::MessageContent) -> tdlib::types::Message {
        message(137, id, DAY, 0, content)
    }

    fn texts(versions: &[MessageVersion]) -> Vec<String> {
        versions
            .iter()
            .map(|version| match &version.content {
                tdlib::enums::MessageContent::MessageText(data) => data.text.text.clone(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn fingerprints_ignore_what_is_not_an_edit() {
        // A live location that moves or changes its period is not edited.
        assert_eq!(
            fingerprint(&live_location(60)),
            fingerprint(&live_location(900))
        );
        assert_ne!(fingerprint(&text("hi")), fingerprint(&text("hi!")));
        assert_ne!(fingerprint(&text("hi")), fingerprint(&photo("hi")));
        assert!(fingerprint(&text("137")).ends_with("\n137"));
        assert!(fingerprint(&photo("caption")).ends_with("\ncaption"));
    }

    #[test]
    fn edits_keep_the_previous_versions() {
        let day = i64::from(DAY);
        let mut store = store();
        store
            .save_message(&chat_message(1, text("one")), day)
            .unwrap();
        assert_eq!(texts(&store.versions(137, 1).unwrap()), ["one"]);

        store
            .update_content(137, 1, &text("two"), day + 20)
            .unwrap();
        store.set_edit_date(137, 1, DAY + 25).unwrap();
        store
            .update_content(137, 1, &text("three"), day + 30)
            .unwrap();

        let versions = store.versions(137, 1).unwrap();
        assert_eq!(texts(&versions), ["one", "two", "three"]);
        assert_eq!(
            versions.iter().map(|v| v.since).collect::<Vec<_>>(),
            [day, day + 25, day + 30]
        );

        // The same content again is not a new version.
        store
            .update_content(137, 1, &text("three"), day + 40)
            .unwrap();
        assert_eq!(store.versions(137, 1).unwrap().len(), 3);

        // Messages that are not archived get no versions.
        store.update_content(137, 2, &text("x"), day + 40).unwrap();
        assert!(store.versions(137, 2).unwrap().is_empty());
    }

    /// A message saved again with another content, e.g. loaded after an edit
    /// made while the application was not running, keeps the old version.
    #[test]
    fn edits_missed_while_offline_are_kept() {
        let mut store = store();
        store
            .save_message(&chat_message(1, text("old")), 10)
            .unwrap();

        let mut edited = chat_message(1, text("new"));
        edited.edit_date = DAY + 60;
        store.save_message(&edited, 20).unwrap();
        store.save_message(&edited, 30).unwrap();

        let versions = store.versions(137, 1).unwrap();
        assert_eq!(texts(&versions), ["old", "new"]);
        assert_eq!(versions[1].since, i64::from(DAY + 60));
    }

    #[test]
    fn deleted_messages_are_returned_by_range() {
        let mut store = store();
        for id in 1..=5 {
            store
                .save_message(&chat_message(id, text(&id.to_string())), 10)
                .unwrap();
        }
        store.mark_deleted(137, &[2, 4, 99], 50).unwrap();
        // A second deletion keeps the first time.
        store.mark_deleted(137, &[2], 60).unwrap();

        let ids = |lower, upper| -> Vec<(i64, i64)> {
            store
                .deleted_messages(137, lower, upper)
                .unwrap()
                .into_iter()
                .map(|m| (m.message.id, m.deleted_at))
                .collect()
        };
        assert_eq!(ids(1, 5), [(4, 50), (2, 50)]);
        assert_eq!(ids(3, 5), [(4, 50)]);
        assert_eq!(ids(5, 5), []);
        assert!(store.deleted_messages(138, 1, 5).unwrap().is_empty());
        assert_eq!(store.deleted_at(137, 2).unwrap(), Some(50));
        assert_eq!(store.deleted_at(137, 3).unwrap(), None);
    }

    #[test]
    fn forgotten_messages_are_gone_with_their_versions() {
        let mut store = store();
        store
            .save_message(&chat_message(1, text("one")), 10)
            .unwrap();
        store.update_content(137, 1, &text("two"), 20).unwrap();
        store.mark_deleted(137, &[1], 30).unwrap();

        store.forget(137, &[1]).unwrap();
        assert!(store.versions(137, 1).unwrap().is_empty());
        assert!(store.deleted_messages(137, 0, 10).unwrap().is_empty());
        assert_eq!(store.statistics().unwrap().edits, 0);
    }

    #[test]
    fn pruning_keeps_what_was_seen_or_deleted_recently() {
        let mut store = store();
        store
            .save_message(&chat_message(1, text("old")), 10)
            .unwrap();
        store
            .update_content(137, 1, &text("older edit"), 11)
            .unwrap();
        store
            .save_message(&chat_message(2, text("seen")), 10)
            .unwrap();
        store
            .save_message(&chat_message(2, text("seen")), 100)
            .unwrap();
        store
            .save_message(&chat_message(3, text("deleted")), 10)
            .unwrap();
        store.mark_deleted(137, &[3], 100).unwrap();

        store.prune(50).unwrap();

        let statistics = store.statistics().unwrap();
        assert_eq!(statistics.messages, 2);
        assert_eq!(statistics.deleted_messages, 1);
        assert_eq!(statistics.edits, 0);
        assert!(store.versions(137, 1).unwrap().is_empty());
    }

    #[test]
    fn clearing_removes_everything() {
        let mut store = store();
        store
            .save_message(&chat_message(1, text("one")), 10)
            .unwrap();
        store.update_content(137, 1, &text("two"), 20).unwrap();
        store.mark_deleted(137, &[1], 30).unwrap();
        store.clear().unwrap();
        assert_eq!(
            store.statistics().unwrap(),
            ArchiveStatistics {
                size: store.statistics().unwrap().size,
                ..Default::default()
            }
        );
    }

    #[test]
    fn the_database_survives_reopening() {
        let dir = temp_dir::TempDir::new().unwrap();
        let path = dir.path().join("archive").join("message-archive.sqlite");
        {
            let mut store = Store::open(&path).unwrap();
            store
                .save_message(&chat_message(1, text("one")), 10)
                .unwrap();
            store.mark_deleted(137, &[1], 20).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.deleted_at(137, 1).unwrap(), Some(20));
    }

    #[test]
    fn disappearing_messages_are_not_archivable() {
        let message = chat_message(1, text("one"));
        assert!(is_archivable(&message, false));
        assert!(!is_archivable(&message, true));
        assert!(!is_archivable(
            &tdlib::types::Message {
                auto_delete_in: 86400.0,
                ..message.clone()
            },
            false
        ));
        assert!(!is_archivable(
            &tdlib::types::Message {
                self_destruct_type: Some(tdlib::enums::MessageSelfDestructType::Immediately),
                ..message.clone()
            },
            false
        ));
    }

    /// The archive on its worker thread answers reads after the writes queued
    /// before them, and does nothing while it is disabled.
    #[test]
    fn the_worker_keeps_the_order_and_the_switch() {
        isolated(|| {
            let context = gtk::glib::MainContext::ref_thread_default();
            let archive = MessageArchive::in_memory();

            archive.save_message(chat_message(1, text("ignored")));
            archive.mark_deleted(137, vec![1]);
            assert!(context
                .block_on(archive.deleted_messages(137, 0, 10))
                .is_empty());

            archive.set_enabled(true);
            archive.save_message(chat_message(1, text("one")));
            archive.update_content(137, 1, text("two"));
            archive.mark_deleted(137, vec![1]);
            let deleted = context.block_on(archive.deleted_messages(137, 0, 10));
            assert_eq!(deleted.len(), 1);
            assert_eq!(
                texts(&context.block_on(archive.versions(137, 1))),
                ["one", "two"]
            );

            archive.forget(137, vec![1]);
            assert!(context.block_on(archive.versions(137, 1)).is_empty());
        });
    }
}
