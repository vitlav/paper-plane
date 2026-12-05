use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::OnceLock;

use glib::subclass::Signal;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::ChatId;
use crate::types::MessageId;

/// A page of the photo and video messages of a chat, as returned by
/// `Chat::search_media_messages`.
pub(crate) struct MediaSearchPage {
    /// The media messages, in reverse chronological order.
    pub(crate) messages: Vec<model::Message>,
    /// The id from which the next page must be requested, or `0` if there are
    /// no more messages.
    pub(crate) next_from_message_id: MessageId,
}

/// A page of the messages of a chat matching a search filter, as returned by
/// `Chat::search_filtered_messages`.
pub(crate) struct FilteredSearchPage {
    /// The matching messages, in reverse chronological order.
    pub(crate) messages: Vec<model::Message>,
    /// The id from which the next page must be requested, or `0` if there are
    /// no more messages.
    pub(crate) next_from_message_id: MessageId,
}

#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "ChatType")]
pub(crate) enum ChatType {
    Private(model::User),
    BasicGroup(model::BasicGroup),
    Supergroup(model::Supergroup),
    Secret(model::SecretChat),
}

impl ChatType {
    pub(crate) fn from_td_object(
        _type: &tdlib::enums::ChatType,
        session: &model::ClientStateSession,
    ) -> Self {
        use tdlib::enums::ChatType::*;

        match _type {
            Private(data) => {
                let user = session.user_or_fetch(data.user_id);
                Self::Private(user)
            }
            BasicGroup(data) => {
                let basic_group = session.basic_group(data.basic_group_id);
                Self::BasicGroup(basic_group)
            }
            Supergroup(data) => {
                let supergroup = session.supergroup(data.supergroup_id);
                Self::Supergroup(supergroup)
            }
            Secret(data) => {
                let secret_chat = session.secret_chat(data.secret_chat_id);
                Self::Secret(secret_chat)
            }
        }
    }

    pub(crate) fn user(&self) -> Option<model::User> {
        Some(match self {
            ChatType::Private(user) => user.to_owned(),
            ChatType::Secret(secret_chat) => secret_chat.user_(),
            _ => return None,
        })
    }

    pub(crate) fn basic_group(&self) -> Option<&model::BasicGroup> {
        Some(match self {
            ChatType::BasicGroup(basic_group) => basic_group,
            _ => return None,
        })
    }

    pub(crate) fn supergroup(&self) -> Option<&model::Supergroup> {
        Some(match self {
            ChatType::Supergroup(supergroup) => supergroup,
            _ => return None,
        })
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::Chat)]
    pub(crate) struct Chat {
        pub(super) messages: RefCell<HashMap<MessageId, glib::WeakRef<model::Message>>>,
        /// The chat history model that currently displays this chat, if any.
        pub(super) history: glib::WeakRef<model::ChatHistoryModel>,
        /// Cache of the messages that are replied to by the messages of this
        /// chat, keyed by `(chat_id, message_id)`. A value of `None` means
        /// that the replied message doesn't exist (e.g. it was deleted).
        ///
        /// This exists so that reply previews don't issue a TDLib request
        /// every time they are shown.
        pub(super) replied_messages: RefCell<HashMap<(ChatId, MessageId), Option<model::Message>>>,
        /// The messages that the user is deleting. Their deletion is not
        /// kept by the message archive: they are removed from it instead.
        pub(super) own_deletions: RefCell<HashSet<MessageId>>,
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) id: Cell<ChatId>,
        #[property(get, set, construct_only)]
        pub(super) chat_type: OnceCell<ChatType>,
        #[property(get)]
        pub(super) block_list: RefCell<Option<model::BoxedBlockList>>,
        #[property(get)]
        pub(super) title: RefCell<String>,
        #[property(get)]
        pub(super) avatar: RefCell<Option<model::Avatar>>,
        #[property(get)]
        pub(super) last_read_inbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) last_read_outbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) is_marked_as_unread: Cell<bool>,
        #[property(get)]
        pub(super) last_message: RefCell<Option<model::Message>>,
        #[property(get)]
        pub(super) unread_mention_count: Cell<i32>,
        #[property(get)]
        pub(super) unread_count: Cell<i32>,
        /// The time in seconds after which the new messages of the chat are
        /// deleted, or 0 if they aren't deleted automatically.
        #[property(get)]
        pub(super) message_auto_delete_time: Cell<i32>,
        #[property(get)]
        pub(super) draft_message: RefCell<Option<model::BoxedDraftMessage>>,
        #[property(get)]
        pub(super) notification_settings: RefCell<model::BoxedChatNotificationSettings>,
        #[property(get = Self::actions)]
        pub(super) actions: OnceCell<model::ChatActionList>,
        #[property(get)]
        pub(super) permissions: RefCell<model::BoxedChatPermissions>,
        #[property(get)]
        pub(super) available_reactions: RefCell<model::BoxedChatAvailableReactions>,
        /// The topics of the chat, if it is a forum. They are created when
        /// they are first needed.
        pub(super) forum_topics: OnceCell<model::ForumTopicList>,
        /// The message whose reply keyboard (or reply request) the composer
        /// shows. Only loaded once `load_reply_markup_message` asks for it.
        #[property(get)]
        pub(super) reply_markup_message: RefCell<Option<model::Message>>,
        /// The id of the message with the reply keyboard, or 0.
        pub(super) reply_markup_message_id: Cell<MessageId>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Chat {
        const NAME: &'static str = "Chat";
        type Type = super::Chat;
    }

    impl ObjectImpl for Chat {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("new-message")
                        .param_types([model::Message::static_type()])
                        .build(),
                    Signal::builder("deleted-message")
                        .param_types([model::Message::static_type()])
                        .build(),
                ]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }

    impl Chat {
        pub(crate) fn actions(&self) -> model::ChatActionList {
            self.actions
                .get_or_init(|| model::ChatActionList::from(&*self.obj()))
                .to_owned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct Chat(ObjectSubclass<imp::Chat>);
}

impl Chat {
    pub(crate) fn new(session: &model::ClientStateSession, td_chat: tdlib::types::Chat) -> Self {
        let obj: Self = glib::Object::builder()
            .property("session", session)
            .property("id", td_chat.id)
            .property(
                "chat-type",
                ChatType::from_td_object(&td_chat.r#type, session),
            )
            .build();

        let imp = obj.imp();

        imp.block_list
            .replace(td_chat.block_list.map(model::BoxedBlockList));
        imp.title.replace(td_chat.title);
        imp.avatar.replace(td_chat.photo.map(model::Avatar::from));
        imp.last_read_inbox_message_id
            .set(td_chat.last_read_inbox_message_id);
        imp.last_read_outbox_message_id
            .set(td_chat.last_read_outbox_message_id);
        imp.is_marked_as_unread.set(td_chat.is_marked_as_unread);
        imp.last_message.replace(
            td_chat
                .last_message
                .map(|message| obj.insert_message(message)),
        );
        imp.unread_mention_count.set(td_chat.unread_mention_count);
        imp.unread_count.set(td_chat.unread_count);
        imp.message_auto_delete_time
            .set(td_chat.message_auto_delete_time);
        imp.draft_message
            .replace(td_chat.draft_message.map(model::BoxedDraftMessage));
        imp.notification_settings
            .replace(model::BoxedChatNotificationSettings(
                td_chat.notification_settings,
            ));
        imp.permissions
            .replace(model::BoxedChatPermissions(td_chat.permissions));
        imp.available_reactions
            .replace(model::BoxedChatAvailableReactions(
                td_chat.available_reactions,
            ));
        imp.reply_markup_message_id
            .set(td_chat.reply_markup_message_id);

        obj
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        let imp = self.imp();

        match update {
            ChatAction(update) => {
                self.actions().handle_update(update);
                // TODO: Remove this at some point. Widgets should use the `items-changed` signal
                // for updating their state in the future.
                self.notify_actions();
            }
            ChatDraftMessage(update) => {
                self.set_draft_message(update.draft_message.map(model::BoxedDraftMessage));
            }
            ChatBlockList(update) => {
                self.set_block_list(update.block_list.map(model::BoxedBlockList))
            }
            ChatIsMarkedAsUnread(update) => self.set_marked_as_unread(update.is_marked_as_unread),
            ChatLastMessage(update) => {
                self.set_last_message(update.last_message.map(|m| self.insert_message(m)));
            }
            ChatNotificationSettings(update) => {
                self.set_notification_settings(model::BoxedChatNotificationSettings(
                    update.notification_settings,
                ));
            }
            ChatPermissions(update) => {
                self.set_permissions(model::BoxedChatPermissions(update.permissions))
            }
            ChatAvailableReactions(update) => self.set_available_reactions(
                model::BoxedChatAvailableReactions(update.available_reactions),
            ),
            ChatPhoto(update) => self.set_avatar(update.photo.map(Into::into)),
            ChatReplyMarkup(update) => {
                let message = update
                    .reply_markup_message
                    .map(|message| self.insert_message(message));
                self.set_reply_markup_message(message);
            }
            ChatReadInbox(update) => {
                self.set_last_read_inbox_message_id(update.last_read_inbox_message_id);
                self.set_unread_count(update.unread_count);
            }
            ChatReadOutbox(update) => {
                self.set_last_read_outbox_message_id(update.last_read_outbox_message_id);
            }
            ChatTitle(update) => self.set_title(update.title),
            ChatMessageAutoDeleteTime(update) => {
                self.set_message_auto_delete_time(update.message_auto_delete_time)
            }
            ChatUnreadMentionCount(update) => {
                self.set_unread_mention_count(update.unread_mention_count)
            }
            DeleteMessages(data) => {
                let mut messages = imp.messages.borrow_mut();

                if data.from_cache {
                    // The messages have been removed from TDLib's local cache. They are still
                    // available on the server, so this doesn't affect the UI. We only drop our
                    // references to them to stay in sync with TDLib's cache.
                    for id in &data.message_ids {
                        messages.remove(id);
                    }
                } else {
                    drop(messages);
                    self.handle_deleted_messages(data.message_ids, data.is_permanent);
                }
            }
            MessageContent(ref data) => {
                if let Some(archive) = self.archive() {
                    archive.update_content(self.id(), data.message_id, data.new_content.clone());
                }
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageEdited(ref data) => {
                if let Some(archive) = self.archive() {
                    archive.set_edit_date(self.id(), data.message_id, data.edit_date);
                }
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageInteractionInfo(ref data) => {
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageSendSucceeded(data) => {
                let old_message = self.message(data.old_message_id);
                imp.messages.borrow_mut().remove(&data.old_message_id);

                let message = self.insert_message(data.message);

                if let Some(old_message) = old_message {
                    self.emit_by_name::<()>("deleted-message", &[&old_message]);
                }
                self.emit_by_name::<()>("new-message", &[&message]);
                if let Some(topics) = imp.forum_topics.get() {
                    topics.handle_message(&message);
                }
            }
            NewMessage(data) => {
                let message = self.insert_message(data.message);

                self.emit_by_name::<()>("new-message", &[&message]);
                if let Some(topics) = imp.forum_topics.get() {
                    topics.handle_message(&message);
                }
            }
            ForumTopicInfo(_) | ForumTopic(_) => {
                if let Some(topics) = imp.forum_topics.get() {
                    topics.handle_update(update);
                }
            }
            MessageMentionRead(update) => {
                self.set_unread_mention_count(update.unread_mention_count)
            }
            _ => {}
        }
    }

    pub(crate) fn session_(&self) -> model::ClientStateSession {
        self.session().unwrap()
    }

    /// The id of the TDLib client of this chat, or an error if its session is
    /// gone. Requests of a history that is still loading can outlive the
    /// session, e.g. while the application quits.
    pub(crate) fn client_id(&self) -> Result<crate::types::ClientId, tdlib::types::Error> {
        self.session()
            .and_then(|session| session.client())
            .map(|client| client.id())
            .ok_or_else(|| tdlib::types::Error {
                code: 500,
                message: "The session of the chat is closed".to_owned(),
            })
    }

    /// The chat history model that currently displays this chat, if any.
    ///
    /// The chat only holds a weak reference to the model, so it stays alive
    /// only while its widget keeps a strong reference to it.
    pub(crate) fn history(&self) -> Option<model::ChatHistoryModel> {
        self.imp().history.upgrade()
    }

    /// Sets the chat history model that displays this chat.
    pub(crate) fn set_history(&self, history: &model::ChatHistoryModel) {
        self.imp().history.set(Some(history));
    }

    /// Whether the chat is a forum, whose messages are split into topics.
    pub(crate) fn is_forum(&self) -> bool {
        self.chat_type()
            .supergroup()
            .is_some_and(|supergroup| supergroup.is_forum())
    }

    /// The topics of the chat, or `None` if it isn't a forum.
    pub(crate) fn forum_topics(&self) -> Option<model::ForumTopicList> {
        if !self.is_forum() {
            return None;
        }
        Some(
            self.imp()
                .forum_topics
                .get_or_init(|| model::ForumTopicList::new(self))
                .clone(),
        )
    }

    pub(crate) fn is_blocked(&self) -> bool {
        matches!(
            self.block_list(),
            Some(model::BoxedBlockList(tdlib::enums::BlockList::Main))
        )
    }

    fn set_block_list(&self, block_list: Option<model::BoxedBlockList>) {
        if self.block_list() == block_list {
            return;
        }
        self.imp().block_list.replace(block_list);
        self.notify_block_list();
    }

    fn set_message_auto_delete_time(&self, time: i32) {
        if self.message_auto_delete_time() == time {
            return;
        }
        self.imp().message_auto_delete_time.set(time);
        self.notify_message_auto_delete_time();
    }

    fn set_title(&self, title: String) {
        if self.title() == title {
            return;
        }
        self.imp().title.replace(title);
        self.notify_title();
    }

    fn set_avatar(&self, avatar: Option<model::Avatar>) {
        if self.avatar() == avatar {
            return;
        }
        self.imp().avatar.replace(avatar);
        self.notify_avatar();
    }

    fn set_last_read_inbox_message_id(&self, id: MessageId) {
        if self.last_read_inbox_message_id() == id {
            return;
        }
        self.imp().last_read_inbox_message_id.set(id);
        self.notify_last_read_inbox_message_id();
    }

    fn set_last_read_outbox_message_id(&self, id: MessageId) {
        if self.last_read_outbox_message_id() == id {
            return;
        }
        self.imp().last_read_outbox_message_id.set(id);
        self.notify_last_read_outbox_message_id();
    }

    fn set_marked_as_unread(&self, is_marked_as_unread: bool) {
        if self.is_marked_as_unread() == is_marked_as_unread {
            return;
        }
        self.imp().is_marked_as_unread.set(is_marked_as_unread);
        self.notify_is_marked_as_unread();
    }

    fn set_last_message(&self, last_message: Option<model::Message>) {
        if self.last_message() == last_message {
            return;
        }
        self.imp().last_message.replace(last_message);
        self.notify_last_message();
    }

    fn set_unread_mention_count(&self, unread_mention_count: i32) {
        if self.unread_mention_count() == unread_mention_count {
            return;
        }
        self.imp().unread_mention_count.set(unread_mention_count);
        self.notify_unread_mention_count();
    }

    fn set_unread_count(&self, unread_count: i32) {
        if self.unread_count() == unread_count {
            return;
        }
        self.imp().unread_count.set(unread_count);
        self.notify_unread_count()
    }

    fn set_draft_message(&self, draft_message: Option<model::BoxedDraftMessage>) {
        if self.draft_message() == draft_message {
            return;
        }
        self.imp().draft_message.replace(draft_message);
        self.notify_draft_message();
    }

    fn set_notification_settings(
        &self,
        notification_settings: model::BoxedChatNotificationSettings,
    ) {
        if self.notification_settings() == notification_settings {
            return;
        }
        self.imp()
            .notification_settings
            .replace(notification_settings);
        self.notify_notification_settings();
    }

    pub(crate) fn is_own_chat(&self) -> bool {
        self.chat_type().user() == Some(self.session_().me_())
    }

    pub(crate) fn is_replies_chat(&self) -> bool {
        self.id() == 1271266957 || self.id() == 708513
    }

    fn set_permissions(&self, permissions: model::BoxedChatPermissions) {
        if self.permissions() == permissions {
            return;
        }
        self.imp().permissions.replace(permissions);
        self.notify_permissions();
    }

    fn set_reply_markup_message(&self, message: Option<model::Message>) {
        let imp = self.imp();
        imp.reply_markup_message_id
            .set(message.as_ref().map(|m| m.id()).unwrap_or_default());
        if *imp.reply_markup_message.borrow() == message {
            return;
        }
        imp.reply_markup_message.replace(message);
        self.notify_reply_markup_message();
    }

    /// Loads the message with the reply keyboard of the chat, which the chat
    /// only knows by id until an update brings it.
    pub(crate) async fn load_reply_markup_message(&self) {
        let id = self.imp().reply_markup_message_id.get();
        if id == 0 || self.reply_markup_message().is_some() {
            return;
        }
        match self.fetch_message(id).await {
            // The keyboard may have changed while loading.
            Ok(message) if self.imp().reply_markup_message_id.get() == id => {
                self.set_reply_markup_message(Some(message));
            }
            Ok(_) => {}
            Err(e) => log::warn!("Error loading the message with the reply keyboard: {e:?}"),
        }
    }

    fn set_available_reactions(&self, available_reactions: model::BoxedChatAvailableReactions) {
        if self.available_reactions().0 == available_reactions.0 {
            return;
        }
        self.imp().available_reactions.replace(available_reactions);
        self.notify_available_reactions();
    }

    /// Returns whether reactions can be sent in this chat, according to the
    /// chat's settings.
    pub(crate) fn can_react(&self) -> bool {
        match &self.available_reactions().0 {
            tdlib::enums::ChatAvailableReactions::All(_) => true,
            tdlib::enums::ChatAvailableReactions::Some(data) => data
                .reactions
                .iter()
                .any(|reaction| !matches!(reaction, tdlib::enums::ReactionType::Paid)),
        }
    }

    pub(crate) fn connect_new_message<F: Fn(&Self, model::Message) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("new-message", true, move |values| {
            let obj = values[0].get().unwrap();
            let message = values[1].get().unwrap();
            f(obj, message);
            None
        })
    }

    pub(crate) fn connect_deleted_message<F: Fn(&Self, model::Message) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("deleted-message", true, move |values| {
            let obj = values[0].get().unwrap();
            let message = values[1].get().unwrap();
            f(obj, message);
            None
        })
    }

    /// Deletes several messages with one TDLib request.
    ///
    /// Messages that are already deleted, and only kept by the message
    /// archive, are removed from the archive instead.
    pub(crate) async fn delete_messages(
        &self,
        ids: Vec<i64>,
        revoke: bool,
    ) -> Result<(), tdlib::types::Error> {
        let client_id = self.client_id()?;

        let (archived, ids): (Vec<i64>, Vec<i64>) = ids
            .into_iter()
            .partition(|id| self.message(*id).is_some_and(|m| m.is_deleted()));
        if !archived.is_empty() {
            self.forget_deleted_messages(archived);
        }
        if ids.is_empty() {
            return Ok(());
        }

        self.imp().own_deletions.borrow_mut().extend(&ids);
        let result =
            tdlib::functions::delete_messages(self.id(), ids.clone(), revoke, client_id).await;
        if result.is_err() {
            let mut own_deletions = self.imp().own_deletions.borrow_mut();
            for id in &ids {
                own_deletions.remove(id);
            }
        }
        result
    }

    /// The message archive of the session, if it is enabled and this chat
    /// may be archived (secret chats are not).
    fn archive(&self) -> Option<model::MessageArchive> {
        if matches!(self.chat_type(), ChatType::Secret(_)) {
            return None;
        }
        let archive = self.session()?.message_archive();
        archive.is_enabled().then_some(archive)
    }

    /// Handles the deletion of messages by TDLib. Deleted messages that the
    /// message archive keeps stay in the history, marked as deleted; the
    /// others, and the ones that the user deleted, are removed.
    fn handle_deleted_messages(&self, ids: Vec<MessageId>, is_permanent: bool) {
        let (own, others): (Vec<MessageId>, Vec<MessageId>) = {
            let mut own_deletions = self.imp().own_deletions.borrow_mut();
            ids.into_iter().partition(|id| own_deletions.remove(id))
        };

        let archive = self.archive().filter(|_| is_permanent);
        if let Some(archive) = &archive {
            archive.mark_deleted(self.id(), others.clone());
        }
        if let Some(session) = self.session() {
            if !own.is_empty() {
                session.message_archive().forget(self.id(), own.clone());
            }
        }

        let now = glib::DateTime::now_utc()
            .map(|now| now.to_unix())
            .unwrap_or_default();
        let mut removed = Vec::new();
        let mut kept = Vec::new();
        {
            let mut messages = self.imp().messages.borrow_mut();
            for id in own {
                removed.extend(messages.remove(&id).and_then(|m| m.upgrade()));
            }
            for id in others {
                let Some(message) = messages.get(&id).and_then(|m| m.upgrade()) else {
                    messages.remove(&id);
                    continue;
                };
                if archive.is_some() && message.is_archived() {
                    message.set_deleted_at(now);
                    kept.push(message);
                } else {
                    messages.remove(&id);
                    removed.push(message);
                }
            }
        }

        for message in &removed {
            self.emit_by_name::<()>("deleted-message", &[message]);
        }
        // The topics of a forum show their last message, which may be gone.
        if let Some(topics) = self.imp().forum_topics.get() {
            for message in removed.iter().chain(&kept) {
                topics.handle_message(message);
            }
        }
    }

    /// Removes messages that are already deleted from the message archive
    /// and from the history.
    pub(crate) fn forget_deleted_messages(&self, ids: Vec<MessageId>) {
        if let Some(session) = self.session() {
            session.message_archive().forget(self.id(), ids.clone());
        }
        let removed: Vec<model::Message> = {
            let mut messages = self.imp().messages.borrow_mut();
            ids.iter()
                .filter_map(|id| messages.remove(id).and_then(|m| m.upgrade()))
                .collect()
        };
        for message in removed {
            self.emit_by_name::<()>("deleted-message", &[&message]);
        }
    }

    /// Forwards the messages of the chat `from` to this chat, keeping the
    /// "Forwarded from" header. The sent messages arrive through the usual
    /// updates, like any other sent message.
    pub(crate) async fn forward_messages(
        &self,
        from: &model::Chat,
        ids: Vec<i64>,
    ) -> Result<(), tdlib::types::Error> {
        let client_id = self.client_id()?;

        for chunk in forward_chunks(ids) {
            tdlib::functions::forward_messages(
                self.id(),
                None,
                from.id(),
                chunk,
                None,
                false,
                false,
                client_id,
            )
            .await?;
        }

        Ok(())
    }

    /// Returns the `Message` of the specified id, if present in the cache.
    pub(crate) fn message(&self, id: MessageId) -> Option<model::Message> {
        self.imp()
            .messages
            .borrow()
            .get(&id)
            .and_then(|message| message.upgrade())
    }

    /// Inserts a TDLib message into the cache and returns the corresponding `Message`.
    ///
    /// The cache only holds weak references to its messages, so a `Message` stays alive
    /// only while somebody else keeps a strong reference to it (e.g. a `ChatHistoryModel`
    /// or the `last-message` property). If a message with the same id is still alive, it
    /// is returned instead of creating a new one.
    pub(crate) fn insert_message(&self, td_message: tdlib::types::Message) -> model::Message {
        let message_id = td_message.id;
        let mut messages = self.imp().messages.borrow_mut();

        // Drop the weak references to the messages that are not alive anymore, so that
        // the cache doesn't grow unboundedly.
        messages.retain(|_, message| message.upgrade().is_some());

        let archive = self
            .archive()
            .filter(|_| model::message_archive_is_archivable(&td_message, false));
        if let Some(archive) = &archive {
            archive.save_message(td_message.clone());
        }

        if let Some(message) = messages.get(&message_id).and_then(|m| m.upgrade()) {
            if archive.is_some() {
                message.set_archived(true);
            }
            return message;
        }

        let message = model::Message::new(self, td_message);
        message.set_archived(archive.is_some());

        let weak_message = glib::WeakRef::new();
        weak_message.set(Some(&message));
        messages.insert(message_id, weak_message);

        message
    }

    /// Returns the `Message` of the specified id, if present in the cache. Otherwise it
    /// fetches it from the server and then it returns the result.
    pub(crate) async fn fetch_message(
        &self,
        id: MessageId,
    ) -> Result<model::Message, tdlib::types::Error> {
        if let Some(message) = self.message(id) {
            return Ok(message);
        }

        let client_id = self.client_id()?;
        let result = tdlib::functions::get_message(self.id(), id, client_id).await;
        // The session may have gone while waiting for the answer.
        self.client_id()?;

        result.map(|r| {
            let tdlib::enums::Message::Message(message) = r;

            self.insert_message(message)
        })
    }

    /// Returns the message with the specified id of the chat with the specified id,
    /// or `None` if the message doesn't exist (e.g. it was deleted).
    ///
    /// The result, including negative ones, is cached, so that reply previews
    /// don't issue a TDLib request every time they are shown. Note that the
    /// replied message can belong to another chat, e.g. for replies to messages
    /// in channels' comment sections.
    pub(crate) async fn fetch_reply_target(
        &self,
        chat_id: ChatId,
        message_id: MessageId,
    ) -> Result<Option<model::Message>, tdlib::types::Error> {
        const MAX_CACHED_REPLIED_MESSAGES: usize = 100;

        if let Some(cached) = self
            .imp()
            .replied_messages
            .borrow()
            .get(&(chat_id, message_id))
        {
            return Ok(cached.clone());
        }

        let result = if chat_id == 0 || chat_id == self.id() {
            self.fetch_message(message_id).await.map(Some)
        } else if let Some(chat) = self.session().and_then(|session| session.try_chat(chat_id)) {
            chat.fetch_message(message_id).await.map(Some)
        } else {
            // The chat doesn't exist anymore, so the message doesn't either
            Ok(None)
        };

        let mut replied_messages = self.imp().replied_messages.borrow_mut();

        if replied_messages.len() >= MAX_CACHED_REPLIED_MESSAGES {
            replied_messages.clear();
        }

        match result {
            Ok(message) => {
                replied_messages.insert((chat_id, message_id), message.clone());
                Ok(message)
            }
            // A "MessageIdInvalid" error means that the message doesn't exist
            // anymore (e.g. it was deleted), so the negative result can be cached
            Err(err) if err.code == 400 => {
                replied_messages.insert((chat_id, message_id), None);
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    /// Returns the messages of the chat, in reverse chronological order, starting from
    /// the message with the id `from_id`, or from the last message if `from_id` is 0.
    ///
    /// If `offset` is negative, `-offset` messages newer than `from_id` are included in
    /// the result. See `getChatHistory` in the TDLib documentation for more details.
    ///
    /// Only the messages of the forum topic with the id `topic_id` are
    /// returned, unless it is 0.
    pub(crate) async fn get_history(
        &self,
        topic_id: i32,
        from_id: MessageId,
        offset: i32,
        limit: i32,
    ) -> Result<Vec<model::Message>, tdlib::types::Error> {
        let client_id = self.client_id()?;
        let result = if topic_id == 0 {
            tdlib::functions::get_chat_history(self.id(), from_id, offset, limit, false, client_id)
                .await
        } else {
            tdlib::functions::get_forum_topic_history(
                self.id(),
                topic_id,
                from_id,
                offset,
                limit,
                client_id,
            )
            .await
        };
        // The session may have gone while waiting for the answer.
        self.client_id()?;

        let tdlib::enums::Messages::Messages(data) = result?;

        let messages: Vec<model::Message> = data
            .messages
            .into_iter()
            .flatten()
            .map(|m| self.insert_message(m))
            .collect();

        Ok(self.with_deleted_messages(messages, from_id, offset).await)
    }

    /// Adds the deleted messages kept by the message archive to a page of the
    /// history returned by TDLib, which has none of them.
    ///
    /// The page covers the ids from its oldest message to `from_id` (older
    /// messages) or to its newest message (newer messages), so that the
    /// pages of a history cover every id between them. A page reaching the
    /// newest or the oldest end of the history covers everything beyond too.
    async fn with_deleted_messages(
        &self,
        mut messages: Vec<model::Message>,
        from_id: MessageId,
        offset: i32,
    ) -> Vec<model::Message> {
        let Some(archive) = self.archive() else {
            return messages;
        };

        let oldest = messages.iter().map(|m| m.id()).min();
        let newest = messages.iter().map(|m| m.id()).max();
        let reaches_newest = newest.is_some() && newest == self.last_message().map(|m| m.id());

        let upper = if reaches_newest || (offset >= 0 && from_id == 0) {
            MessageId::MAX
        } else if offset >= 0 {
            from_id - 1
        } else {
            match newest {
                Some(newest) => newest,
                // Nothing newer than `from_id`.
                None => return messages,
            }
        };
        // Without messages older than `from_id`, this is the oldest end of
        // the history.
        let lower = oldest.unwrap_or(MessageId::MIN);

        let deleted = archive.deleted_messages(self.id(), lower, upper).await;
        if deleted.is_empty() || self.session().is_none() {
            return messages;
        }

        let known: HashSet<MessageId> = messages.iter().map(|m| m.id()).collect();
        for deleted in deleted {
            if known.contains(&deleted.message.id) {
                continue;
            }
            messages.push(self.insert_deleted_message(deleted));
        }
        // Newest first, like the pages of TDLib.
        messages.sort_by_key(|m| std::cmp::Reverse(m.id()));
        messages
    }

    /// Inserts a deleted message of the message archive into the cache.
    fn insert_deleted_message(&self, deleted: model::DeletedMessage) -> model::Message {
        let message_id = deleted.message.id;
        if let Some(message) = self.message(message_id) {
            message.set_archived(true);
            message.set_deleted_at(deleted.deleted_at);
            return message;
        }

        let message = model::Message::new(self, deleted.message);
        message.set_archived(true);
        message.set_deleted_at(deleted.deleted_at);

        let weak_message = glib::WeakRef::new();
        weak_message.set(Some(&message));
        self.imp()
            .messages
            .borrow_mut()
            .insert(message_id, weak_message);

        message
    }

    /// Searches for the messages of this chat matching the `filter`, e.g. the
    /// files or the links shared in it, in reverse chronological order,
    /// starting from the message with the id `from_id` (inclusive), or from
    /// the last message if `from_id` is 0.
    ///
    /// See `searchChatMessages` in the TDLib documentation for more details.
    /// Only the messages that match `query` are found, if it is not empty.
    pub(crate) async fn search_filtered_messages(
        &self,
        filter: tdlib::enums::SearchMessagesFilter,
        query: &str,
        from_id: MessageId,
        limit: i32,
    ) -> Result<FilteredSearchPage, tdlib::types::Error> {
        let client_id = self.client_id()?;
        let result = tdlib::functions::search_chat_messages(
            self.id(),
            None,
            query.to_owned(),
            None,
            from_id,
            0,
            limit,
            Some(filter),
            client_id,
        )
        .await;
        // The session may have gone while waiting for the answer.
        self.client_id()?;

        let tdlib::enums::FoundChatMessages::FoundChatMessages(data) = result?;

        Ok(FilteredSearchPage {
            next_from_message_id: data.next_from_message_id,
            messages: data
                .messages
                .into_iter()
                .map(|m| self.insert_message(m))
                .collect(),
        })
    }

    /// Searches for the photo and video messages of this chat, in reverse
    /// chronological order, starting from the message with the id `from_id`
    /// (inclusive), or from the last message if `from_id` is 0.
    ///
    /// See `searchChatMessages` in the TDLib documentation for more details.
    pub(crate) async fn search_media_messages(
        &self,
        from_id: MessageId,
        limit: i32,
    ) -> Result<MediaSearchPage, tdlib::types::Error> {
        let client_id = self.client_id()?;
        let result = tdlib::functions::search_chat_messages(
            self.id(),
            None,
            String::new(),
            None,
            from_id,
            0,
            limit,
            Some(tdlib::enums::SearchMessagesFilter::PhotoAndVideo),
            client_id,
        )
        .await;

        let tdlib::enums::FoundChatMessages::FoundChatMessages(data) = result?;

        Ok(MediaSearchPage {
            next_from_message_id: data.next_from_message_id,
            messages: data
                .messages
                .into_iter()
                .map(|m| self.insert_message(m))
                .collect(),
        })
    }

    /// The id of the oldest message of this chat, or of its forum topic
    /// `topic`, that mentions the user and was not seen yet, if TDLib knows
    /// one.
    ///
    /// The mentions are found with `searchChatMessages`, newest first, so the
    /// oldest one of the first page is taken: as in the official clients,
    /// the mentions are visited from the oldest, and viewing one marks it as
    /// read, so the next one is found next time.
    pub(crate) async fn oldest_unread_mention(
        &self,
        topic: Option<&model::ForumTopic>,
    ) -> Result<Option<MessageId>, tdlib::types::Error> {
        let client_id = self.client_id()?;
        let result = tdlib::functions::search_chat_messages(
            self.id(),
            topic.map(|topic| topic.message_topic()),
            String::new(),
            None,
            0,
            0,
            UNREAD_MENTIONS_PAGE,
            Some(tdlib::enums::SearchMessagesFilter::UnreadMention),
            client_id,
        )
        .await;

        let tdlib::enums::FoundChatMessages::FoundChatMessages(data) = result?;

        Ok(oldest_message_id(&data.messages))
    }

    pub(crate) async fn mark_as_read(&self) -> Result<(), tdlib::types::Error> {
        if let Some(message) = self.last_message() {
            tdlib::functions::view_messages(
                self.id(),
                vec![message.id()],
                None,
                true,
                self.client_id()?,
            )
            .await?;
        }

        tdlib::functions::toggle_chat_is_marked_as_unread(self.id(), false, self.client_id()?).await
    }

    pub(crate) async fn mark_as_unread(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::toggle_chat_is_marked_as_unread(self.id(), true, self.client_id()?).await
    }
}

/// The most messages TDLib forwards with one request.
const FORWARD_LIMIT: usize = 100;

/// Splits the ids into requests of at most `FORWARD_LIMIT`, oldest first, so
/// that the forwarded messages keep their order.
fn forward_chunks(mut ids: Vec<i64>) -> Vec<Vec<i64>> {
    ids.sort_unstable();
    ids.chunks(FORWARD_LIMIT).map(<[i64]>::to_vec).collect()
}

/// How many unread mentions are asked for to find the oldest one. A chat
/// with more starts at the oldest of the newest ones.
const UNREAD_MENTIONS_PAGE: i32 = 100;

/// The id of the oldest of the found messages, whatever their order.
fn oldest_message_id(messages: &[tdlib::types::Message]) -> Option<MessageId> {
    messages.iter().map(|message| message.id).min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_support::*;

    /// The mention button goes to the oldest unread mention, whatever order
    /// TDLib found them in, and to none when there are none.
    #[test]
    fn the_oldest_unread_mention_is_visited_first() {
        let found = |ids: &[i64]| -> Vec<tdlib::types::Message> {
            ids.iter()
                .map(|&id| message(ME, id, DAY, 0, text("@me")))
                .collect()
        };
        assert_eq!(oldest_message_id(&found(&[])), None);
        assert_eq!(oldest_message_id(&found(&[137])), Some(137));
        assert_eq!(oldest_message_id(&found(&[300, 137, 200])), Some(137));
    }

    /// The Replies chat has one id on the production and one on the test DC
    /// (#467).
    #[test]
    fn replies_chat_on_both_data_centers() {
        isolated(|| {
            let session = session();
            add_user(&session, REPLIES);
            assert!(add_private_chat(&session, REPLIES, REPLIES, "Replies").is_replies_chat());
            add_user(&session, 708513);
            assert!(add_private_chat(&session, 708513, 708513, "Replies").is_replies_chat());
            assert!(!add_chat(&session, ME).is_replies_chat());
        });
    }

    /// The message cache holds its messages weakly: a message lives while
    /// something shows it, and the same object is returned meanwhile
    /// (78359245).
    #[test]
    fn the_message_cache_holds_messages_weakly() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);
            let history = model::ChatHistoryModel::new(&chat);
            new_message(&session, message(ME, 1, DAY, 0, text("one")));
            let first = chat.message(1).expect("message 1 is cached");
            assert_eq!(chat.message(1).as_ref(), Some(&first));

            // Nothing shows message 1 any more: it is gone from the cache,
            // while message 2, shown by another history, stays.
            drop(first);
            drop(history);
            let _other = model::ChatHistoryModel::new(&chat);
            new_message(&session, message(ME, 2, DAY, 0, text("two")));
            assert!(chat.message(1).is_none(), "the cache kept message 1 alive");
            assert!(chat.message(2).is_some(), "a shown message is not kept");
        });
    }

    /// Messages that TDLib only drops from its local cache are not deleted
    /// from the chat; deleted ones are (78359245).
    #[test]
    fn messages_dropped_from_the_tdlib_cache_are_not_deleted() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);
            let _history = model::ChatHistoryModel::new(&chat);
            new_message(&session, message(ME, 1, DAY, 0, text("one")));
            new_message(&session, message(ME, 2, DAY, 0, text("two")));

            let deleted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            chat.connect_closure(
                "deleted-message",
                false,
                glib::closure_local!(
                    #[strong]
                    deleted,
                    move |_: model::Chat, message: model::Message| {
                        deleted.borrow_mut().push(message.id())
                    }
                ),
            );
            let delete = |id, from_cache: bool| {
                session.handle_update(tdlib::enums::Update::DeleteMessages(
                    tdlib::types::UpdateDeleteMessages {
                        chat_id: ME,
                        message_ids: vec![id],
                        is_permanent: !from_cache,
                        from_cache,
                    },
                ))
            };

            delete(1, true);
            assert!(
                deleted.borrow().is_empty(),
                "a message dropped from the cache was deleted"
            );
            assert!(chat.message(1).is_none());

            delete(2, false);
            assert_eq!(*deleted.borrow(), [2]);
        });
    }

    fn deleted_signals(chat: &model::Chat) -> std::rc::Rc<std::cell::RefCell<Vec<MessageId>>> {
        let deleted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        chat.connect_deleted_message(glib::clone!(
            #[strong]
            deleted,
            move |_, message| deleted.borrow_mut().push(message.id())
        ));
        deleted
    }

    fn content_text(content: &tdlib::enums::MessageContent) -> String {
        match content {
            tdlib::enums::MessageContent::MessageText(data) => data.text.text.clone(),
            other => format!("{other:?}"),
        }
    }

    /// With the message archive enabled, deleted messages stay in the chat,
    /// marked as deleted; the ones the user deleted are removed.
    #[test]
    fn archived_messages_stay_marked_as_deleted() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);
            session.message_archive().set_enabled(true);
            let _history = model::ChatHistoryModel::new(&chat);
            let deleted = deleted_signals(&chat);
            for id in 1..=3 {
                new_message(&session, message(ME, id, DAY, 0, text("137")));
            }

            delete_messages(&session, ME, &[1]);
            assert!(
                deleted.borrow().is_empty(),
                "an archived message was removed"
            );
            let first = chat.message(1).expect("the deleted message stays");
            assert!(first.is_deleted());

            // Deleted by the user: removed, and gone from the archive.
            chat.imp().own_deletions.borrow_mut().insert(2);
            delete_messages(&session, ME, &[2]);
            assert_eq!(*deleted.borrow(), [2]);
            assert!(chat.imp().own_deletions.borrow().is_empty());

            // Removing an already deleted message only touches the archive.
            let context = glib::MainContext::ref_thread_default();
            context
                .block_on(chat.delete_messages(vec![1], true))
                .unwrap();
            assert_eq!(*deleted.borrow(), [2, 1]);
            assert!(context.block_on(first.versions()).is_empty());
        });
    }

    /// Without the archive, or in secret chats, deleted messages are removed.
    #[test]
    fn deleted_messages_are_removed_without_the_archive() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);
            let _history = model::ChatHistoryModel::new(&chat);
            let deleted = deleted_signals(&chat);
            new_message(&session, message(ME, 1, DAY, 0, text("one")));
            delete_messages(&session, ME, &[1]);
            assert_eq!(*deleted.borrow(), [1]);

            add_user(&session, 42);
            let secret = add_secret_chat(&session, 1042, 7, 42);
            session.message_archive().set_enabled(true);
            let _secret_history = model::ChatHistoryModel::new(&secret);
            let secret_deleted = deleted_signals(&secret);
            new_message(&session, message(1042, 1, DAY, 0, text("secret")));
            delete_messages(&session, 1042, &[1]);
            assert_eq!(*secret_deleted.borrow(), [1]);
        });
    }

    /// Edits keep the previous contents of a message.
    #[test]
    fn edits_are_kept_as_versions() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);
            session.message_archive().set_enabled(true);
            let _history = model::ChatHistoryModel::new(&chat);
            new_message(&session, message(ME, 1, DAY, 0, text("first")));
            session.handle_update(tdlib::enums::Update::MessageContent(
                tdlib::types::UpdateMessageContent {
                    chat_id: ME,
                    message_id: 1,
                    new_content: text("second"),
                },
            ));
            session.handle_update(tdlib::enums::Update::MessageEdited(
                tdlib::types::UpdateMessageEdited {
                    chat_id: ME,
                    message_id: 1,
                    edit_date: DAY + 60,
                    reply_markup: None,
                },
            ));

            let message = chat.message(1).unwrap();
            assert!(message.is_edited());
            let versions = glib::MainContext::ref_thread_default().block_on(message.versions());
            assert_eq!(
                versions
                    .iter()
                    .map(|v| content_text(&v.content))
                    .collect::<Vec<_>>(),
                ["first", "second"]
            );
            assert_eq!(versions[1].since, i64::from(DAY + 60));
        });
    }

    /// The deleted messages of the archive are added to the pages of the
    /// history, so that consecutive pages cover every id between them.
    #[test]
    fn deleted_messages_are_added_to_history_pages() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);
            session.message_archive().set_enabled(true);
            let history = model::ChatHistoryModel::new(&chat);
            for id in 1..=8 {
                new_message(&session, message(ME, id, DAY, 0, text(&id.to_string())));
            }
            delete_messages(&session, ME, &[1, 3, 5, 8]);
            // Messages that are not shown any more are only in the archive.
            drop(history);

            let context = glib::MainContext::ref_thread_default();
            let page = |ids: &[MessageId], from_id, offset| -> Vec<(MessageId, bool)> {
                let messages = ids.iter().map(|id| {
                    chat.message(*id).unwrap_or_else(|| {
                        model::Message::new(&chat, message(ME, *id, DAY, 0, text("tdlib")))
                    })
                });
                context
                    .block_on(chat.with_deleted_messages(messages.collect(), from_id, offset))
                    .iter()
                    .map(|m| (m.id(), m.is_deleted()))
                    .collect()
            };

            // The newest page reaches the newest end: 8 is newer than all.
            assert_eq!(
                page(&[7, 6, 4], 0, 0),
                [(8, true), (7, false), (6, false), (5, true), (4, false)]
            );
            // An older page covers up to the message it starts from.
            assert_eq!(page(&[2], 4, 0), [(3, true), (2, false)]);
            // An empty older page is the oldest end of the history.
            assert_eq!(page(&[], 2, 0), [(1, true)]);
            // A page of newer messages covers up to its newest message.
            assert_eq!(page(&[2, 4], 2, -2), [(4, false), (3, true), (2, false)]);
            assert!(page(&[], 7, -2).is_empty());

            session.message_archive().set_enabled(false);
            assert_eq!(page(&[7, 6, 4], 0, 0), [(7, false), (6, false), (4, false)]);
        });
    }

    /// Requests of a chat whose session is gone fail instead of panicking.
    #[test]
    fn requests_after_the_session_is_gone_fail() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);
            let message = model::Message::new(&chat, message(ME, 1, DAY, 0, text("hi")));
            drop(session);
            assert!(chat.session().is_none());

            let context = glib::MainContext::ref_thread_default();
            let error = context.block_on(chat.get_history(0, 0, 0, 10)).unwrap_err();
            assert_eq!(error.code, 500);
            assert!(context.block_on(chat.fetch_message(1)).is_err());

            // The other requests started after quitting fail too.
            assert_eq!(
                context.block_on(chat.mark_as_unread()).unwrap_err().code,
                500
            );
            assert_eq!(context.block_on(chat.mark_as_read()).unwrap_err().code, 500);
            assert_eq!(
                context
                    .block_on(model::SponsoredMessage::request(&chat))
                    .unwrap_err()
                    .code,
                500
            );
            assert_eq!(
                context.block_on(message.delete(true)).unwrap_err().code,
                500
            );
            assert_eq!(
                context
                    .block_on(message.available_reactions())
                    .unwrap_err()
                    .code,
                500
            );
            // A reply into another chat is not found, not a panic.
            assert!(matches!(
                context.block_on(chat.fetch_reply_target(42, 1)),
                Ok(None)
            ));
            // Fire-and-forget requests give up quietly.
            message.fetch_properties();
            message.toggle_reaction(model::reaction_type_from_key("👍"));
            while context.iteration(false) {}
        });
    }

    #[test]
    fn forwarding_is_split_into_sorted_chunks() {
        assert!(forward_chunks(vec![]).is_empty());

        let ids: Vec<i64> = (1..=250).rev().collect();
        let chunks = forward_chunks(ids);
        assert_eq!(chunks.len(), 3);
        assert_eq!(
            chunks.iter().map(Vec::len).collect::<Vec<_>>(),
            [100, 100, 50]
        );
        assert_eq!(chunks.concat(), (1..=250).collect::<Vec<i64>>());

        // Exactly one full request, not an extra empty one.
        assert_eq!(forward_chunks((1..=100).collect()).len(), 1);
    }
}
