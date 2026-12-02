use std::cell::Cell;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::collections::VecDeque;

use gio::prelude::*;
use gio::subclass::prelude::*;
use glib::clone;
use gtk::gio;
use gtk::glib;
use thiserror::Error;

use crate::model;
use crate::types::MessageId;

/// The maximum number of newer messages TDLib can return in a single
/// `getChatHistory` request through a negative offset.
const MAX_NEWER_MESSAGES: i32 = 99;

/// The number of newer messages requested when loading a window of messages
/// around the anchor. The rest of the request limit is filled with older
/// messages, so that the window is balanced.
const AROUND_NEWER_MESSAGES: i32 = 50;

#[derive(Error, Debug)]
pub(crate) enum ChatHistoryError {
    #[error("The chat history is already loading messages")]
    AlreadyLoading,
    #[error("TDLib error: {0:?}")]
    Tdlib(tdlib::types::Error),
}

/// The outcome of integrating a message into its media album.
enum AlbumHandling {
    /// The message must be inserted into the list as a normal row.
    Row,
    /// The message was merged into its album, which is already displayed by
    /// the row of its representative. Nothing must be inserted.
    Merged,
    /// The message was merged into its album and the row of `replaced` must
    /// be replaced with one on behalf of `representative`.
    Promoted {
        replaced: model::Message,
        representative: model::Message,
    },
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatHistoryModel {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) is_loading_older: Cell<bool>,
        pub(super) is_loading_newer: Cell<bool>,
        /// The message id from which the initial messages are loaded.
        pub(super) anchor: Cell<MessageId>,
        /// Whether this history is anchored at the last read message of a chat
        /// with unread messages.
        pub(super) is_unread_anchor: Cell<bool>,
        /// Whether all the messages newer than the loaded ones are already in
        /// the list.
        pub(super) at_newest: Cell<bool>,
        pub(super) list: RefCell<VecDeque<model::ChatHistoryItem>>,
        /// Messages that arrived while `at_newest` was false. They are added to
        /// the list once the messages newer than the loaded ones are loaded.
        pub(super) pending_new_messages: RefCell<VecDeque<model::Message>>,
        /// The media albums that are currently displayed in the list, keyed by
        /// their TDLib media album id.
        ///
        /// The album is displayed by the row of its *representative*, which is
        /// always its oldest message. The other members of the album are not
        /// part of the list; they are owned by the album itself. This map holds
        /// the only strong references to the albums, so entries must be removed
        /// when their album is not displayed anymore.
        pub(super) albums: RefCell<HashMap<i64, model::MediaAlbum>>,
        pub(super) handlers: RefCell<Vec<glib::SignalHandlerId>>,
        /// The forum topic whose messages are shown, or `None` to show all
        /// the messages of the chat.
        pub(super) topic: RefCell<Option<model::ForumTopic>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistoryModel {
        const NAME: &'static str = "ChatHistoryModel";
        type Type = super::ChatHistoryModel;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ChatHistoryModel {
        fn dispose(&self) {
            if let Some(chat) = self.chat.upgrade() {
                for handler in self.handlers.borrow_mut().drain(..) {
                    chat.disconnect(handler);
                }
            }
        }
    }

    impl ListModelImpl for ChatHistoryModel {
        fn item_type(&self) -> glib::Type {
            model::ChatHistoryItem::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(glib::object::Cast::upcast_ref::<glib::Object>)
                .cloned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatHistoryModel(ObjectSubclass<imp::ChatHistoryModel>)
        @implements gio::ListModel;
}

impl ChatHistoryModel {
    /// Creates a `ChatHistoryModel` for the specified chat.
    ///
    /// If the chat has unread messages, the history is anchored at the last
    /// read message, so that the messages are loaded around it instead of the
    /// last message of the chat.
    pub(crate) fn new(chat: &model::Chat) -> Self {
        let anchor = if chat.unread_count() > 0 {
            chat.last_read_inbox_message_id()
        } else {
            0
        };

        log::debug!(
            "Creating chat history model for chat {} (unread_count = {}, anchor = {}, at_newest = {})",
            chat.id(),
            chat.unread_count(),
            anchor,
            anchor == 0,
        );

        Self::with_anchor(chat, None, anchor, anchor != 0, anchor == 0)
    }

    /// Creates a `ChatHistoryModel` for the specified chat, anchored at the
    /// message with the specified id.
    ///
    /// This can be used to show a specific message of a chat, e.g. when
    /// jumping to a replied message, without having to load the whole history
    /// in between.
    pub(crate) fn new_for_message(chat: &model::Chat, message_id: MessageId) -> Self {
        Self::with_anchor(chat, None, message_id, false, false)
    }

    /// Creates a `ChatHistoryModel` for the specified chat at its newest
    /// messages, also when it has unread messages.
    pub(crate) fn new_at_newest(chat: &model::Chat) -> Self {
        Self::with_anchor(chat, None, 0, false, true)
    }

    /// Like [`Self::new`], but only shows the messages of the forum topic
    /// `topic`, anchored at its first unread message.
    pub(crate) fn new_for_topic(chat: &model::Chat, topic: &model::ForumTopic) -> Self {
        let anchor = if topic.unread_count() > 0 {
            topic.last_read_inbox_message_id()
        } else {
            0
        };
        Self::with_anchor(chat, Some(topic), anchor, anchor != 0, anchor == 0)
    }

    /// Like [`Self::new_for_message`], in the forum topic `topic`.
    pub(crate) fn new_for_message_in_topic(
        chat: &model::Chat,
        topic: &model::ForumTopic,
        message_id: MessageId,
    ) -> Self {
        Self::with_anchor(chat, Some(topic), message_id, false, false)
    }

    /// Like [`Self::new_at_newest`], in the forum topic `topic`.
    pub(crate) fn new_at_newest_in_topic(chat: &model::Chat, topic: &model::ForumTopic) -> Self {
        Self::with_anchor(chat, Some(topic), 0, false, true)
    }

    fn with_anchor(
        chat: &model::Chat,
        topic: Option<&model::ForumTopic>,
        anchor: MessageId,
        is_unread_anchor: bool,
        at_newest: bool,
    ) -> Self {
        let obj: ChatHistoryModel = glib::Object::new();

        let imp = obj.imp();
        imp.chat.set(Some(chat));
        imp.topic.replace(topic.cloned());
        imp.anchor.set(anchor);
        imp.is_unread_anchor.set(is_unread_anchor);
        imp.at_newest.set(at_newest);

        chat.set_history(&obj);

        imp.handlers
            .borrow_mut()
            .push(chat.connect_new_message(clone!(
                #[weak]
                obj,
                move |_, message| {
                    if obj.shows(&message) {
                        obj.handle_new_message(message);
                    }
                }
            )));
        imp.handlers
            .borrow_mut()
            .push(chat.connect_deleted_message(clone!(
                #[weak]
                obj,
                move |_, message| {
                    obj.handle_deleted_message(message);
                }
            )));

        obj
    }

    /// Loads older messages from this chat history.
    ///
    /// Returns `true` when more messages can be loaded.
    pub(crate) async fn load_older_messages(&self, limit: i32) -> Result<bool, ChatHistoryError> {
        let imp = self.imp();

        if imp.is_loading_older.get() {
            return Err(ChatHistoryError::AlreadyLoading);
        }

        let from_message_id = imp
            .list
            .borrow()
            .iter()
            .rev()
            .find_map(|item| item.message())
            .map(|m| m.id())
            .unwrap_or(imp.anchor.get());

        log::debug!("load_older_messages: from_message_id = {from_message_id}, limit = {limit}");

        let chat = self.try_chat()?;

        imp.is_loading_older.set(true);

        let result = chat
            .get_history(self.topic_id(), from_message_id, 0, limit)
            .await;

        imp.is_loading_older.set(false);

        let messages = result.map_err(ChatHistoryError::Tdlib)?;

        // Depending on the TDLib version, `getChatHistory` can also return the
        // message with the id `from_message_id`, which is already in the list.
        let messages: Vec<model::Message> = messages
            .into_iter()
            .filter(|m| from_message_id == 0 || m.id() < from_message_id)
            .collect();

        if messages.is_empty() {
            log::debug!("load_older_messages: no messages returned");
            return Ok(false);
        }

        let count = messages.len();
        self.append(messages);
        log::debug!("load_older_messages: appended {count} messages, more = true");
        Ok(true)
    }

    /// Loads a window of messages around the anchor of this chat history.
    pub(crate) async fn load_around_anchor(&self) -> Result<(), ChatHistoryError> {
        let imp = self.imp();

        if imp.is_loading_older.get() {
            return Err(ChatHistoryError::AlreadyLoading);
        }

        let anchor = imp.anchor.get();

        log::debug!(
            "load_around_anchor: anchor = {anchor}, newer_limit = {AROUND_NEWER_MESSAGES}, older_limit = {}",
            AROUND_NEWER_MESSAGES * 2,
        );

        let chat = self.try_chat()?;

        imp.is_loading_older.set(true);

        let result = chat
            .get_history(
                self.topic_id(),
                anchor,
                -AROUND_NEWER_MESSAGES,
                AROUND_NEWER_MESSAGES * 2,
            )
            .await;

        imp.is_loading_older.set(false);

        let messages = result.map_err(ChatHistoryError::Tdlib)?;

        // The chat's last message is the newest one, so if we loaded it, all
        // the messages newer than the anchor are loaded.
        let reached_newest = self.newest_message_id()? == messages.first().map(|m| m.id());

        if !messages.is_empty() {
            let count = messages.len();
            self.append(messages);
            log::debug!("load_around_anchor: appended {count} messages");
        }

        // Depending on the TDLib version, `getChatHistory` might not return the
        // message with the id `anchor` itself.
        if self.find_message_position(anchor).is_none() {
            let message = self
                .try_chat()?
                .fetch_message(anchor)
                .await
                .map_err(ChatHistoryError::Tdlib)?;
            self.insert(message);
        }

        if reached_newest {
            imp.at_newest.set(true);
            self.flush_pending_new_messages();
        }

        log::debug!(
            "load_around_anchor: reached_newest = {reached_newest}, at_newest = {}",
            imp.at_newest.get(),
        );

        Ok(())
    }

    /// Loads messages that are newer than the newest loaded message.
    ///
    /// Returns `true` when more messages can be loaded.
    pub(crate) async fn load_newer_messages(&self, limit: i32) -> Result<bool, ChatHistoryError> {
        let imp = self.imp();

        if imp.at_newest.get() {
            return Ok(false);
        }

        if imp.is_loading_newer.get() {
            return Err(ChatHistoryError::AlreadyLoading);
        }

        let newest_message_id = {
            let list = imp.list.borrow();

            list.front()
                .and_then(|item| item.message())
                .map(|message| match message.media_album() {
                    // The row of an album shows its oldest message, so the
                    // messages newer than the newest member of the album must
                    // be loaded instead of the messages newer than the
                    // representative.
                    Some(album) => album.last_message_id().unwrap_or_else(|| message.id()),
                    None => message.id(),
                })
                .unwrap_or(imp.anchor.get())
        };

        let limit = limit.clamp(1, MAX_NEWER_MESSAGES);

        log::debug!(
            "load_newer_messages: newest_message_id = {newest_message_id}, limit = {limit}"
        );

        let chat = self.try_chat()?;

        imp.is_loading_newer.set(true);

        let result = chat
            .get_history(self.topic_id(), newest_message_id, -limit, limit + 1)
            .await;

        imp.is_loading_newer.set(false);

        let messages = result.map_err(ChatHistoryError::Tdlib)?;

        let messages: Vec<model::Message> = messages
            .into_iter()
            .filter(|m| m.id() > newest_message_id)
            .collect();

        if messages.is_empty() {
            imp.at_newest.set(true);
            self.flush_pending_new_messages();
            log::debug!("load_newer_messages: no newer messages, at_newest = true");
            return Ok(false);
        }

        let count = messages.len();

        // The chat's last message is the newest one: once it is loaded, there
        // is nothing newer, so new messages go straight into the list instead
        // of waiting for a load that returns nothing, which only a further
        // scroll would trigger.
        let reached_newest =
            reaches_newest(self.newest_message_id()?, messages.iter().map(|m| m.id()));

        let mut added = 0usize;
        let mut swaps: Vec<(model::Message, model::Message)> = Vec::new();

        // The messages are ordered from the newest to the oldest. Prepend
        // them from the oldest to the newest, so that the newest message
        // ends up at the front of the list.
        for message in messages.into_iter().rev() {
            match self.handle_album_message(&message) {
                AlbumHandling::Row => {
                    imp.list
                        .borrow_mut()
                        .push_front(model::ChatHistoryItem::for_message(message));
                    added += 1;
                }
                AlbumHandling::Merged => {}
                AlbumHandling::Promoted {
                    replaced,
                    representative,
                } => swaps.push((replaced, representative)),
            }
        }

        if added > 0 {
            self.items_changed(0, 0, added as u32);
        }

        // The swaps are applied after the coalesced emission above, so that
        // every emission is consistent with the state of the list at the time
        // it is sent.
        for (replaced, representative) in swaps {
            self.swap_representative(&replaced, &representative);
        }

        if reached_newest {
            imp.at_newest.set(true);
            self.flush_pending_new_messages();
            log::debug!("load_newer_messages: prepended {count} messages, reached the newest");
            return Ok(false);
        }

        log::debug!("load_newer_messages: prepended {count} messages, more = true");
        Ok(true)
    }

    fn items_changed(&self, position: u32, removed: u32, added: u32) {
        let imp = self.imp();

        // Insert day dividers where needed
        let added = {
            let position = position as usize;
            let added = added as usize;

            let mut list = imp.list.borrow_mut();
            let mut previous_timestamp = if position + added < list.len() {
                list.get(position + added)
                    .and_then(|item| item.message_timestamp())
            } else {
                None
            };
            let mut dividers: Vec<(usize, model::ChatHistoryItem)> = vec![];

            for (index, current) in list.range(position..position + added).enumerate().rev() {
                if let Some(current_timestamp) = current.message_timestamp() {
                    if Some(current_timestamp.ymd()) != previous_timestamp.as_ref().map(|t| t.ymd())
                    {
                        let divider_pos = position + index + 1;
                        dividers.push((
                            divider_pos,
                            model::ChatHistoryItem::for_day_divider(current_timestamp.clone()),
                        ));
                        previous_timestamp = Some(current_timestamp);
                    }
                }
            }

            let dividers_len = dividers.len();
            for (position, item) in dividers {
                list.insert(position, item);
            }

            (added + dividers_len) as u32
        };

        // Check and remove no more needed day divider after removing messages
        let removed = {
            let mut removed = removed as usize;

            if removed > 0 {
                let mut list = imp.list.borrow_mut();
                let position = position as usize;
                let item_before_removed = list.get(position);

                if let Some(model::ChatHistoryItemType::DayDivider(_)) =
                    item_before_removed.map(|i| i.type_())
                {
                    let item_after_removed = if position > 0 {
                        list.get(position - 1)
                    } else {
                        None
                    };

                    match item_after_removed.map(|item| item.type_()) {
                        None | Some(model::ChatHistoryItemType::DayDivider(_)) => {
                            // The message was already removed by `remove()`,
                            // so the divider that was below it has shifted to
                            // `position` itself.
                            list.remove(position);

                            removed += 1;
                        }
                        _ => {}
                    }
                }
            }

            removed as u32
        };

        // Check and remove no more needed day divider after adding messages
        let (position, removed) = {
            let mut removed = removed;
            let mut position = position as usize;

            if added > 0 && position > 0 {
                let mut list = imp.list.borrow_mut();
                let last_added_timestamp = list.get(position).unwrap().message_timestamp().unwrap();
                let next_item = list.get(position - 1);

                if let Some(model::ChatHistoryItemType::DayDivider(date)) =
                    next_item.map(|item| item.type_())
                {
                    if date.ymd() == last_added_timestamp.ymd() {
                        list.remove(position - 1);

                        removed += 1;
                        position -= 1;
                    }
                }
            }

            (position as u32, removed)
        };

        #[cfg(debug_assertions)]
        {
            let len = imp.list.borrow().len() as u32;
            debug_assert!(
                position + added <= len,
                "items_changed({position}, {removed}, {added}): position + added ({}) exceeds n_items ({len})",
                position + added
            );
        }

        self.upcast_ref::<gio::ListModel>()
            .items_changed(position, removed, added);
    }

    fn push_front(&self, message: model::Message) {
        // A history opened while a message was being sent may already have
        // loaded it from TDLib when its new-message update arrives.
        // (Members of albums are not rows; their album ignores duplicates.)
        let id = message.id();
        let is_row = self
            .imp()
            .list
            .borrow()
            .iter()
            .any(|item| item.message().is_some_and(|m| m.id() == id));
        if is_row {
            return;
        }

        match self.handle_album_message(&message) {
            AlbumHandling::Row => {
                self.imp()
                    .list
                    .borrow_mut()
                    .push_front(model::ChatHistoryItem::for_message(message));

                self.items_changed(0, 0, 1);
            }
            AlbumHandling::Merged => {}
            AlbumHandling::Promoted {
                replaced,
                representative,
            } => self.swap_representative(&replaced, &representative),
        }
    }

    fn insert(&self, message: model::Message) {
        match self.handle_album_message(&message) {
            AlbumHandling::Row => {}
            AlbumHandling::Merged => return,
            AlbumHandling::Promoted {
                replaced,
                representative,
            } => {
                self.swap_representative(&replaced, &representative);
                return;
            }
        }

        let imp = self.imp();

        let index = {
            let mut list = imp.list.borrow_mut();

            let index = message_ordering(&list, &message);
            list.insert(index, model::ChatHistoryItem::for_message(message));
            index
        };

        self.items_changed(index as u32, 0, 1);
    }

    fn insert_row(&self, message: model::Message) {
        let imp = self.imp();

        let index = {
            let mut list = imp.list.borrow_mut();

            let index = message_ordering(&list, &message);
            list.insert(index, model::ChatHistoryItem::for_message(message));
            index
        };

        self.items_changed(index as u32, 0, 1);
    }

    fn append(&self, messages: Vec<model::Message>) {
        let imp = self.imp();
        imp.list.borrow_mut().reserve(messages.len());

        let mut added = 0usize;
        let mut swaps: Vec<(model::Message, model::Message)> = Vec::new();

        for message in messages {
            match self.handle_album_message(&message) {
                AlbumHandling::Row => {
                    imp.list
                        .borrow_mut()
                        .push_back(model::ChatHistoryItem::for_message(message));
                    added += 1;
                }
                AlbumHandling::Merged => {}
                AlbumHandling::Promoted {
                    replaced,
                    representative,
                } => swaps.push((replaced, representative)),
            }
        }

        if added > 0 {
            let index = imp.list.borrow().len() - added;
            self.items_changed(index as u32, 0, added as u32);
        }

        // The swaps are applied after the coalesced emission above, so that
        // every emission is consistent with the state of the list at the time
        // it is sent.
        for (replaced, representative) in swaps {
            self.swap_representative(&replaced, &representative);
        }
    }

    /// Integrates a message into its media album before it is inserted into
    /// the list.
    ///
    /// Photos, videos and animations that were sent together as an album
    /// share the same non-zero `media_album_id`. Such messages don't get
    /// individual rows: the first member of an album that is seen becomes its
    /// *representative* and its row displays the whole album, and every
    /// further member is added to the album instead. The representative is
    /// always the oldest message of the album, so the position of the album
    /// row in the list matches its position.
    ///
    /// The row of the album is updated through the `items-changed` signal of
    /// the album's store, so merging a message into an existing album doesn't
    /// change this list model. An album is only displayed as such once it has
    /// at least two members; before that, its representative is displayed as
    /// a normal message.
    fn handle_album_message(&self, message: &model::Message) -> AlbumHandling {
        use tdlib::enums::MessageContent;

        let album_id = message.media_album_id();
        let is_groupable = matches!(
            message.content().0,
            MessageContent::MessagePhoto(_)
                | MessageContent::MessageVideo(_)
                | MessageContent::MessageAnimation(_)
        );

        if album_id == 0 || !is_groupable {
            return AlbumHandling::Row;
        }

        let album = {
            let mut albums = self.imp().albums.borrow_mut();

            match albums.get(&album_id) {
                Some(album) => album.clone(),
                None => {
                    let album = model::MediaAlbum::new(album_id);
                    album.add_message(message.clone());
                    // The message is the first member of the album that is
                    // seen, so it becomes its representative. It is displayed
                    // as a normal row until a second member is loaded.
                    message.set_media_album(Some(&album));
                    albums.insert(album_id, album);
                    return AlbumHandling::Row;
                }
            }
        };

        let old_representative = album.first_message();
        let len_before = album.len();
        album.add_message(message.clone());
        let was_added = album.len() != len_before;

        let is_older = old_representative
            .as_ref()
            .is_some_and(|old| message.id() < old.id());

        // When the album goes from one to two members, the row of its
        // representative must be rebound, so that it is displayed as an album
        // instead of a normal message.
        let needs_rebind = was_added && album.len() == 2;

        if !is_older && !needs_rebind {
            // The message is newer than the representative, so the album row
            // keeps its position and is updated through the store.
            return AlbumHandling::Merged;
        }

        let (replaced, representative) = if is_older {
            // The message is older than the current representative, so it
            // replaces it. The replaced message stays part of the album, but
            // it is not displayed as a row anymore.
            if let Some(old_representative) = old_representative.as_ref() {
                old_representative.set_media_album(None);
            }
            message.set_media_album(Some(&album));

            (
                old_representative.unwrap_or_else(|| message.clone()),
                message.clone(),
            )
        } else {
            // The representative keeps its role; only its row must be
            // rebound.
            let representative = old_representative.unwrap_or_else(|| message.clone());
            (representative.clone(), representative)
        };

        AlbumHandling::Promoted {
            replaced,
            representative,
        }
    }

    /// Replaces the row that displays an album on behalf of `replaced` with
    /// one on behalf of `representative`.
    ///
    /// Both messages must belong to the same media album and the album
    /// back-pointers must already be up to date. Removing and reinserting
    /// separately lets `items_changed` fix up the day dividers around the
    /// album.
    fn swap_representative(&self, replaced: &model::Message, representative: &model::Message) {
        self.remove(replaced.clone());
        self.insert_row(representative.clone());
    }

    fn remove(&self, message: model::Message) {
        let imp = self.imp();

        // Put this in a block, so that we only need to borrow the list once and the runtime
        // borrow checker does not panic in Self::items_changed when it borrows the list again.
        let index = {
            let mut list = imp.list.borrow_mut();

            // The elements in this list are ordered. While the day dividers are ordered
            // only by their date time, the messages are additionally sorted by their id. We
            // can exploit this by applying a binary search.
            let index = list
                .binary_search_by(|m| match m.type_() {
                    model::ChatHistoryItemType::Message(other_message) => {
                        message.id().cmp(&other_message.id())
                    }
                    model::ChatHistoryItemType::DayDivider(date_time) => {
                        let ordering = glib::DateTime::from_unix_utc(message.date() as i64)
                            .unwrap()
                            .cmp(date_time);
                        if let Ordering::Equal = ordering {
                            // We found the day divider of the message. Therefore, the message
                            // must be among the following elements.
                            Ordering::Greater
                        } else {
                            ordering
                        }
                    }
                })
                .ok();

            match index {
                Some(index) => {
                    list.remove(index);
                    index as u32
                }
                // The message is not in this list, e.g. because it was never
                // loaded. There is nothing to remove.
                None => return,
            }
        };

        self.items_changed(index, 1, 0);
    }

    fn handle_new_message(&self, message: model::Message) {
        if !self.imp().at_newest.get() {
            // There might be messages between the newest loaded message and
            // this one that are not loaded yet. Keep the message pending
            // instead of creating a hole in the list.
            log::debug!(
                "New message {} queued as pending (not at newest yet)",
                message.id(),
            );
            self.imp()
                .pending_new_messages
                .borrow_mut()
                .push_back(message);
            return;
        }

        log::debug!(
            "New message {} pushed to the front of the history",
            message.id(),
        );
        self.push_front(message);
    }

    fn handle_deleted_message(&self, message: model::Message) {
        self.imp()
            .pending_new_messages
            .borrow_mut()
            .retain(|m| m.id() != message.id());

        let album_id = message.media_album_id();
        if album_id != 0 {
            let album = self.imp().albums.borrow().get(&album_id).cloned();
            if let Some(album) = album {
                self.remove_album_message(&album, &message);
                return;
            }
        }

        self.remove(message);
    }

    /// Removes a deleted message from its media album and adjusts the album
    /// row accordingly.
    ///
    /// The album is displayed as long as it has at least two members. When it
    /// goes below that, its row becomes a normal message row or is removed.
    fn remove_album_message(&self, album: &model::MediaAlbum, message: &model::Message) {
        let was_representative = album.first_message_id() == Some(message.id());

        album.remove_message(message.id());

        if album.len() >= 2 {
            if was_representative {
                // The next-oldest message becomes the representative and
                // takes the place of the deleted one.
                let new_representative = album.first_message().unwrap();
                new_representative.set_media_album(Some(album));
                self.remove(message.clone());
                self.insert_row(new_representative);
            } else {
                // The album row is updated through the store's
                // `items-changed` signal.
            }
            return;
        }

        // The album is not displayed as an album anymore, so it is forgotten.
        // It will be created again if its messages are loaded again.
        self.imp().albums.borrow_mut().remove(&album.id());

        if album.is_empty() {
            // The deleted message was the only member and therefore the row.
            self.remove(message.clone());
            return;
        }

        let remaining = album.first_message().unwrap();
        remaining.set_media_album(None);

        if was_representative {
            // The remaining message was only displayed inside the album row:
            // rebind the row of the deleted message as a normal row of the
            // remaining message.
            self.remove(message.clone());
            self.insert_row(remaining);
        } else {
            // The row shows the remaining message itself, which must be
            // rebound as a normal message row.
            self.remove(remaining.clone());
            self.insert_row(remaining);
        }
    }

    fn flush_pending_new_messages(&self) {
        let imp = self.imp();

        let pending: Vec<model::Message> =
            imp.pending_new_messages.borrow_mut().drain(..).collect();
        log::debug!("Flushing {} pending new messages", pending.len());

        // The messages are ordered from the oldest to the newest. Prepend them
        // in order, so that the newest message ends up at the front of the list.
        for message in pending {
            self.push_front(message);
        }
    }

    /// Returns the position of the message with the specified id in this chat
    /// history, if it is loaded.
    pub(crate) fn find_message_position(&self, message_id: MessageId) -> Option<u32> {
        // Every message in the list is also alive in the message cache of the
        // chat, so we can use it to compare against the day dividers.
        let message = self.imp().chat.upgrade()?.message(message_id)?;

        let list = self.imp().list.borrow();

        list.binary_search_by(|item| match item.type_() {
            model::ChatHistoryItemType::Message(other_message) => {
                message_id.cmp(&other_message.id())
            }
            model::ChatHistoryItemType::DayDivider(date_time) => {
                let ordering = glib::DateTime::from_unix_utc(message.date() as i64)
                    .unwrap()
                    .cmp(date_time);
                if let Ordering::Equal = ordering {
                    // We found the day divider of the message. Therefore, the message
                    // must be among the following elements.
                    Ordering::Greater
                } else {
                    ordering
                }
            }
        })
        .ok()
        .map(|index| index as u32)
        .or_else(|| {
            // The message may be a member of a media album that is displayed
            // by the row of its representative.
            drop(list);

            let album_id = message.media_album_id();
            if album_id == 0 {
                return None;
            }

            let album = self.imp().albums.borrow().get(&album_id).cloned()?;
            let representative_id = album.first_message_id()?;
            if representative_id == message_id {
                // The message is the representative itself, so it was already
                // covered by the search above.
                return None;
            }

            self.find_message_position(representative_id)
        })
    }

    /// The message id from which this chat history loads the initial messages.
    pub(crate) fn anchor(&self) -> MessageId {
        self.imp().anchor.get()
    }

    /// Whether this chat history is anchored at the last read message of a
    /// chat with unread messages.
    pub(crate) fn is_unread_anchor(&self) -> bool {
        self.imp().is_unread_anchor.get()
    }

    /// Whether all the messages newer than the loaded ones are already in the
    /// list.
    pub(crate) fn at_newest(&self) -> bool {
        self.imp().at_newest.get()
    }

    /// The chat, or an error if it was dropped while a load was in flight
    /// (the chat was closed or the session ended).
    /// The forum topic whose messages are shown, if any.
    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.borrow().clone()
    }

    /// The id of the forum topic whose messages are shown, or 0.
    fn topic_id(&self) -> i32 {
        self.imp().topic.borrow().as_ref().map_or(0, |t| t.id())
    }

    /// Whether `message` belongs to this history, i.e. to its topic.
    fn shows(&self, message: &model::Message) -> bool {
        self.imp()
            .topic
            .borrow()
            .as_ref()
            .is_none_or(|topic| topic.contains(message))
    }

    /// The id of the newest message of the chat or of the topic.
    fn newest_message_id(&self) -> Result<Option<MessageId>, ChatHistoryError> {
        match self.topic() {
            Some(topic) => Ok(topic.last_message().map(|m| m.id())),
            None => Ok(self.try_chat()?.last_message().map(|m| m.id())),
        }
    }

    fn try_chat(&self) -> Result<model::Chat, ChatHistoryError> {
        self.imp().chat.upgrade().ok_or_else(|| {
            ChatHistoryError::Tdlib(tdlib::types::Error {
                code: 500,
                message: "The chat of the history is gone".to_owned(),
            })
        })
    }
}

/// Returns the position at which the message must be inserted in the list.
fn message_ordering(list: &VecDeque<model::ChatHistoryItem>, message: &model::Message) -> usize {
    list.partition_point(|item| match item.type_() {
        model::ChatHistoryItemType::Message(other_message) => other_message.id() > message.id(),
        model::ChatHistoryItemType::DayDivider(date_time) => {
            let message_timestamp = glib::DateTime::from_unix_utc(message.date() as i64)
                .and_then(|t| t.to_local())
                .unwrap();
            // The day dividers are followed by the messages of their day, so a
            // divider must only be placed before messages of older days.
            message_timestamp.ymd() < date_time.ymd()
        }
    })
}

/// Whether a batch of loaded messages reaches the chat's last message, so
/// that nothing newer is left to load.
fn reaches_newest(
    last_message_id: Option<MessageId>,
    loaded: impl IntoIterator<Item = MessageId>,
) -> bool {
    last_message_id.is_some_and(|last| loaded.into_iter().any(|id| id >= last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_support::*;

    const CHAT: i64 = ME;
    const ALBUM: i64 = 777;

    struct Fixture {
        session: model::ClientStateSession,
        chat: model::Chat,
    }

    impl Fixture {
        fn new() -> Self {
            let session = session();
            let chat = add_chat(&session, CHAT);
            Self { session, chat }
        }

        fn text(&self, id: MessageId) {
            new_message(&self.session, message(CHAT, id, DAY, 0, text("hello")));
        }

        fn photo(&self, id: MessageId, album: i64) {
            new_message(&self.session, message(CHAT, id, DAY, album, photo("")));
        }

        fn delete(&self, ids: &[MessageId]) {
            delete_messages(&self.session, CHAT, ids);
        }
    }

    /// The ids of the message rows, from the newest to the oldest, with the
    /// number of album members a row displays (0 for a normal row).
    fn rows(model: &ChatHistoryModel) -> Vec<(MessageId, u32)> {
        (0..model.n_items())
            .filter_map(|i| {
                let item = model.item(i).and_downcast::<model::ChatHistoryItem>()?;
                let message = item.message()?.clone();
                let members = message.media_album().map_or(0, |album| album.len());
                Some((message.id(), members))
            })
            .collect()
    }

    #[test]
    fn loads_fail_without_a_panic_once_the_chat_is_gone() {
        isolated(|| {
            let f = Fixture::new();
            f.text(1);
            let model = ChatHistoryModel::new(&f.chat);
            let chat = f.chat.downgrade();
            drop(f);
            assert!(chat.upgrade().is_none(), "the chat outlived its session");

            let context = glib::MainContext::ref_thread_default();
            assert!(matches!(
                context.block_on(model.load_older_messages(10)),
                Err(ChatHistoryError::Tdlib(_))
            ));
            assert!(matches!(
                context.block_on(model.load_newer_messages(10)),
                Err(ChatHistoryError::Tdlib(_)) | Ok(false)
            ));
            assert!(matches!(
                context.block_on(model.load_around_anchor()),
                Err(ChatHistoryError::Tdlib(_))
            ));
            assert_eq!(model.find_message_position(1), None);
        });
    }

    #[test]
    fn loading_the_last_message_reaches_the_newest() {
        assert!(reaches_newest(Some(5), [7, 6, 5]));
        // The last message itself is the newest one: nothing newer to load
        assert!(reaches_newest(Some(5), [5, 4, 3]));
        assert!(!reaches_newest(Some(5), [4, 3]));
        assert!(!reaches_newest(None, [4, 3]));
        assert!(!reaches_newest(Some(5), []));
    }

    #[test]
    fn a_topic_history_only_shows_the_messages_of_its_topic() {
        isolated(|| {
            let session = session();
            let chat = add_forum_chat(&session, -100);
            let topics = chat.forum_topics().unwrap();
            let general = topics
                .upsert(forum_topic(-100, 1, "General", 10, true))
                .unwrap();
            let news = topics
                .upsert(forum_topic(-100, 2, "News", 20, false))
                .unwrap();

            let in_news = ChatHistoryModel::new_for_topic(&chat, &news);
            assert!(in_news.at_newest());
            assert_eq!(in_news.topic(), Some(news.clone()));

            new_message(&session, topic_message(-100, 1, 2, "news"));
            new_message(&session, topic_message(-100, 2, 3, "elsewhere"));
            new_message(&session, message(-100, 3, DAY, 0, text("general")));
            assert_eq!(rows(&in_news), [(1, 0)]);

            let in_general = ChatHistoryModel::new_for_topic(&chat, &general);
            new_message(&session, message(-100, 4, DAY, 0, text("general")));
            new_message(&session, topic_message(-100, 5, 1, "general"));
            new_message(&session, topic_message(-100, 6, 2, "news"));
            assert_eq!(rows(&in_general), [(5, 0), (4, 0)]);
        });
    }

    #[test]
    fn new_messages_are_pushed_to_the_front() {
        isolated(|| {
            let f = Fixture::new();
            let model = ChatHistoryModel::new(&f.chat);
            assert!(model.at_newest());

            f.text(1);
            f.text(2);
            assert_eq!(rows(&model), [(2, 0), (1, 0)]);
            // One day divider above the messages
            assert_eq!(model.n_items(), 3);
        });
    }

    #[test]
    fn album_members_share_one_row() {
        isolated(|| {
            let f = Fixture::new();
            let model = ChatHistoryModel::new(&f.chat);

            f.text(1);
            f.photo(2, ALBUM);
            // A single member is displayed as a normal photo.
            assert_eq!(rows(&model), [(2, 1), (1, 0)]);

            f.photo(3, ALBUM);
            f.photo(4, ALBUM);
            assert_eq!(rows(&model), [(2, 3), (1, 0)]);

            // The members are found at the row of the album.
            let album_row = model.find_message_position(2).unwrap();
            assert_eq!(model.find_message_position(4), Some(album_row));
            assert_eq!(model.find_message_position(1), Some(album_row + 1));
        });
    }

    #[test]
    fn an_older_member_becomes_the_representative() {
        isolated(|| {
            let f = Fixture::new();
            let model = ChatHistoryModel::new(&f.chat);

            f.photo(10, ALBUM);
            f.photo(9, ALBUM);
            assert_eq!(rows(&model), [(9, 2)]);
            assert!(f.chat.message(10).unwrap().media_album().is_none());
        });
    }

    #[test]
    fn non_media_messages_are_never_grouped() {
        isolated(|| {
            let f = Fixture::new();
            let model = ChatHistoryModel::new(&f.chat);

            new_message(&f.session, message(CHAT, 1, DAY, ALBUM, text("a")));
            new_message(&f.session, message(CHAT, 2, DAY, ALBUM, text("b")));
            assert_eq!(rows(&model), [(2, 0), (1, 0)]);
        });
    }

    #[test]
    fn deleting_album_members() {
        isolated(|| {
            let f = Fixture::new();
            let model = ChatHistoryModel::new(&f.chat);

            f.text(1);
            for id in 2..=4 {
                f.photo(id, ALBUM);
            }

            // The next-oldest member takes over the row of the representative.
            f.delete(&[2]);
            assert_eq!(rows(&model), [(3, 2), (1, 0)]);

            // With a single member left, it is shown as a normal message.
            f.delete(&[3]);
            assert_eq!(rows(&model), [(4, 0), (1, 0)]);
            assert!(f.chat.message(4).unwrap().media_album().is_none());

            f.delete(&[4]);
            assert_eq!(rows(&model), [(1, 0)]);
        });
    }

    #[test]
    fn deleting_a_newer_member_keeps_the_row() {
        isolated(|| {
            let f = Fixture::new();
            let model = ChatHistoryModel::new(&f.chat);

            for id in 2..=4 {
                f.photo(id, ALBUM);
            }
            f.delete(&[4]);
            assert_eq!(rows(&model), [(2, 2)]);

            f.delete(&[3]);
            assert_eq!(rows(&model), [(2, 0)]);
        });
    }

    #[test]
    fn a_message_already_in_the_list_is_not_added_again() {
        isolated(|| {
            let f = Fixture::new();
            let model = ChatHistoryModel::new(&f.chat);

            f.text(1);
            f.text(2);
            // The same message again, e.g. loaded by a history opened while
            // it was being sent, then announced by updateNewMessage.
            f.text(2);
            assert_eq!(rows(&model), [(2, 0), (1, 0)]);
        });
    }

    #[test]
    fn deleting_an_unloaded_message_is_ignored() {
        isolated(|| {
            let f = Fixture::new();
            let model = ChatHistoryModel::new(&f.chat);

            f.text(1);
            f.delete(&[42]);
            assert_eq!(rows(&model), [(1, 0)]);
        });
    }

    #[test]
    fn new_messages_wait_while_not_at_the_newest() {
        isolated(|| {
            let f = Fixture::new();
            f.text(1);

            let model = ChatHistoryModel::new_for_message(&f.chat, 1);
            assert!(!model.at_newest());
            assert_eq!(model.anchor(), 1);

            f.text(2);
            assert!(rows(&model).is_empty());

            // A deleted pending message is dropped from the queue.
            f.delete(&[2]);
            assert!(model.imp().pending_new_messages.borrow().is_empty());
        });
    }

    #[test]
    fn unread_chats_are_anchored_at_the_last_read_message() {
        isolated(|| {
            let f = Fixture::new();
            f.session.handle_update(tdlib::enums::Update::ChatReadInbox(
                tdlib::types::UpdateChatReadInbox {
                    chat_id: CHAT,
                    last_read_inbox_message_id: 5,
                    unread_count: 3,
                },
            ));

            let model = ChatHistoryModel::new(&f.chat);
            assert_eq!(model.anchor(), 5);
            assert!(model.is_unread_anchor());
            assert!(!model.at_newest());
        });
    }
}
