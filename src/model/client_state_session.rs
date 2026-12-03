use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;

use glib::clone;
use glib::prelude::*;
use glib::subclass::prelude::*;
use glib::Properties;
use gtk::gio::prelude::SettingsExt;
use gtk::glib;

use crate::model;
use crate::types::ChatId;
use crate::types::SecretChatId;
use crate::types::UserId;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ClientStateSession)]
    pub(crate) struct ClientStateSession {
        pub(super) chats: RefCell<HashMap<i64, model::Chat>>,
        pub(super) users: RefCell<HashMap<i64, model::User>>,
        pub(super) basic_groups: RefCell<HashMap<i64, model::BasicGroup>>,
        pub(super) supergroups: RefCell<HashMap<i64, model::Supergroup>>,
        pub(super) secret_chats: RefCell<HashMap<i32, model::SecretChat>>,
        pub(super) downloading_files:
            RefCell<HashMap<i32, Vec<async_channel::Sender<tdlib::types::File>>>>,

        #[property(get, set, construct_only)]
        pub(super) client: glib::WeakRef<model::Client>,
        #[property(get)]
        pub(super) me: glib::WeakRef<model::User>,
        #[property(get = Self::main_chat_list)]
        pub(super) main_chat_list: OnceCell<model::ChatList>,
        #[property(get = Self::archive_chat_list)]
        pub(super) archive_chat_list: OnceCell<model::ChatList>,
        #[property(get = Self::chat_folder_list)]
        pub(super) chat_folder_list: OnceCell<model::ChatFolderList>,
        #[property(get)]
        pub(super) private_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        #[property(get)]
        pub(super) group_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        #[property(get)]
        pub(super) channel_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        pub(super) media_manager: OnceCell<model::MediaManager>,
        pub(super) message_archive: OnceCell<model::MessageArchive>,
        /// Keeps the `message_archive` in sync with its settings.
        pub(super) archive_settings: OnceCell<gtk::gio::Settings>,
        /// The bots whose Mini Apps open without the warning about third
        /// parties (`updateTrustedMiniAppBots`).
        pub(super) trusted_mini_app_bots: RefCell<HashSet<i64>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientStateSession {
        const NAME: &'static str = "ClientStateSession";
        type Type = super::ClientStateSession;
    }

    impl ObjectImpl for ClientStateSession {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            utils::spawn(clone!(
                #[weak]
                obj,
                async move {
                    if let Err(e) = tdlib::functions::set_option(
                        "notification_group_count_max".to_string(),
                        Some(tdlib::enums::OptionValue::Integer(
                            tdlib::types::OptionValueInteger { value: 5 },
                        )),
                        obj.client_().id(),
                    )
                    .await
                    {
                        log::warn!(
                            "Error setting the notification_group_count_max option: {:?}",
                            e
                        );
                    }

                    obj.fetch_chats();
                }
            ));
        }
    }

    impl ClientStateSession {
        /// Returns the main chat list.
        pub(crate) fn main_chat_list(&self) -> model::ChatList {
            self.main_chat_list
                .get_or_init(|| model::ChatList::new(&self.obj(), tdlib::enums::ChatList::Main))
                .to_owned()
        }

        /// Returns the list of archived chats.
        pub(crate) fn archive_chat_list(&self) -> model::ChatList {
            self.archive_chat_list
                .get_or_init(|| model::ChatList::new(&self.obj(), tdlib::enums::ChatList::Archive))
                .to_owned()
        }

        pub(crate) fn chat_folder_list(&self) -> model::ChatFolderList {
            self.chat_folder_list
                .get_or_init(|| model::ChatFolderList::from(&*self.obj()))
                .to_owned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientStateSession(ObjectSubclass<imp::ClientStateSession>);
}

impl ClientStateSession {
    pub(crate) fn new(client: &model::Client, me: tdlib::types::User) -> Self {
        let obj: Self = glib::Object::builder().property("client", client).build();
        obj.imp().me.set(Some(&obj.upsert_user(me)));
        obj
    }

    pub(crate) fn client_(&self) -> model::Client {
        self.client().unwrap()
    }

    pub(crate) fn me_(&self) -> model::User {
        self.me().unwrap()
    }

    /// Returns the [`MediaManager`] used by this session.
    pub(crate) fn media_manager(&self) -> &model::MediaManager {
        self.imp()
            .media_manager
            .get_or_init(|| model::MediaManager::new(self))
    }

    /// Returns the archive of the deleted and edited messages of this
    /// session.
    ///
    /// It is kept in the database directory of the session, so that it is
    /// removed with it when the user logs out. It follows the
    /// `keep-deleted-messages` setting; without the settings schema (unit
    /// tests) it is disabled and only lives in memory.
    pub(crate) fn message_archive(&self) -> model::MessageArchive {
        let imp = self.imp();
        imp.message_archive
            .get_or_init(|| {
                let settings = gtk::gio::SettingsSchemaSource::default()
                    .and_then(|source| source.lookup(crate::config::APP_ID, true))
                    .map(|_| gtk::gio::Settings::new(crate::config::APP_ID));

                let archive = match &settings {
                    Some(_) if !cfg!(test) => model::MessageArchive::open(
                        utils::data_dir()
                            .join(self.client_().database_info().0.directory_base_name)
                            .join("message-archive.sqlite"),
                    ),
                    _ => model::MessageArchive::in_memory(),
                };

                if let Some(settings) = settings {
                    archive.set_enabled(settings.boolean("keep-deleted-messages"));
                    archive.prune(settings.uint("message-archive-retention-days"));
                    settings.connect_changed(
                        Some("keep-deleted-messages"),
                        clone!(
                            #[weak(rename_to = obj)]
                            self,
                            move |settings, key| {
                                obj.message_archive().set_enabled(settings.boolean(key));
                            }
                        ),
                    );
                    let _ = imp.archive_settings.set(settings);
                }

                archive
            })
            .clone()
    }

    /// Whether Telegram vouches for the Mini Apps of the bot.
    pub(crate) fn is_trusted_mini_app_bot(&self, bot_user_id: UserId) -> bool {
        self.imp()
            .trusted_mini_app_bots
            .borrow()
            .contains(&bot_user_id)
    }

    /// The directory of the data the Mini Apps of a bot keep (cookies, local
    /// storage, cache). It is in the database directory of the session, so
    /// logging out removes it.
    pub(crate) fn mini_app_dir(&self, bot_user_id: UserId) -> PathBuf {
        utils::data_dir()
            .join(&self.client_().database_info().0.directory_base_name)
            .join("mini-apps")
            .join(bot_user_id.to_string())
    }

    /// Returns the `model::Chat` of the specified id, if present.
    pub(crate) fn try_chat(&self, id: ChatId) -> Option<model::Chat> {
        self.imp().chats.borrow().get(&id).cloned()
    }

    /// The chat that an update is about, or `None` with a warning if the
    /// session does not know it.
    ///
    /// TDLib sends `updateNewChat` before any other use of a chat id, so this
    /// only misses if that update was lost; the update is then dropped instead
    /// of panicking.
    fn chat_of_update(&self, id: ChatId, update: &tdlib::enums::Update) -> Option<model::Chat> {
        let chat = self.try_chat(id);
        if chat.is_none() {
            // Only the kind of the update: its contents can be the text of a
            // message, which has no place in the log.
            log::warn!(
                "Dropping an {} for the unknown chat {id}",
                update_kind(update)
            );
        }
        chat
    }

    pub(crate) fn upsert_user(&self, td_user: tdlib::types::User) -> model::User {
        let mut users = self.imp().users.borrow_mut();

        match users.entry(td_user.id) {
            Entry::Occupied(entry) => {
                let user = entry.get();
                user.update(td_user);
                user.to_owned()
            }
            Entry::Vacant(entry) => {
                let user = model::User::new(self, td_user);
                entry.insert(user.clone());
                user
            }
        }
    }

    /// Returns the `model::User` of the specified id, or `None` if the user
    /// has not been loaded yet.
    pub(crate) fn try_user(&self, user_id: UserId) -> Option<model::User> {
        self.imp().users.borrow().get(&user_id).cloned()
    }

    /// Returns the `model::User` of the specified id, inserting a placeholder and
    /// fetching the real user from TDLib in the background if it is not yet
    /// cached.
    ///
    /// The "types are returned before their ids" guarantee holds for the update
    /// stream, but not always for results of direct requests such as
    /// `getChatHistory`, which can reference a sender that has not been pushed to
    /// the client yet. A placeholder keeps message construction from
    /// panicking on a not-yet-known sender.
    pub(crate) fn user_or_fetch(&self, user_id: UserId) -> model::User {
        if let Some(user) = self.try_user(user_id) {
            return user;
        }

        log::warn!("User {user_id} referenced before being loaded; fetching it");

        let placeholder = model::User::new_placeholder(self, user_id);
        self.imp()
            .users
            .borrow_mut()
            .insert(user_id, placeholder.clone());

        let client_id = self.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                match tdlib::functions::get_user(user_id, client_id).await {
                    Ok(tdlib::enums::User::User(td_user)) => {
                        session.upsert_user(td_user);
                    }
                    Err(e) => log::warn!("Failed to fetch user {user_id}: {e:?}"),
                }
            }
        ));

        placeholder
    }

    /// Returns the `model::BasicGroup` of the specified id. Panics if the basic group is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::BasicGroup` exists in the list.
    pub(crate) fn basic_group(&self, basic_group_id: i64) -> model::BasicGroup {
        self.imp()
            .basic_groups
            .borrow()
            .get(&basic_group_id)
            .expect("Failed to get expected model::BasicGroup")
            .clone()
    }

    /// Returns the `model::Supergroup` of the specified id. Panics if the supergroup is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::Supergroup` exists in the list.
    pub(crate) fn supergroup(&self, supergroup_id: i64) -> model::Supergroup {
        self.imp()
            .supergroups
            .borrow()
            .get(&supergroup_id)
            .expect("Failed to get expected model::Supergroup")
            .clone()
    }

    /// Returns the `model::SecretChat` of the specified id. Panics if the secret chat is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::SecretChat` exists in the list.
    pub(crate) fn secret_chat(&self, id: SecretChatId) -> model::SecretChat {
        self.imp()
            .secret_chats
            .borrow()
            .get(&id)
            .expect("Failed to get expected model::SecretChat")
            .clone()
    }

    pub(crate) fn fetch_chats(&self) {
        self.archive_chat_list().fetch();
        self.main_chat_list().fetch();
    }

    /// Fetches the contacts of the user.
    pub(crate) async fn fetch_contacts(&self) -> Result<Vec<model::User>, tdlib::types::Error> {
        let result = tdlib::functions::get_contacts(self.client_().id()).await;

        result.map(|data| {
            let tdlib::enums::Users::Users(users) = data;
            users
                .user_ids
                .into_iter()
                .map(|id| self.user_or_fetch(id))
                .collect()
        })
    }

    /// Creates a basic group named `title` with the users of `user_ids`,
    /// which may be empty. Returns the id of the new chat and the users that
    /// could not be added (their privacy settings do not allow it).
    ///
    /// TDLib sends the `updateNewChat` of the chat before the result.
    pub(crate) async fn create_group(
        &self,
        title: String,
        user_ids: Vec<UserId>,
    ) -> Result<(ChatId, Vec<UserId>), tdlib::types::Error> {
        let tdlib::enums::CreatedBasicGroupChat::CreatedBasicGroupChat(created) =
            tdlib::functions::create_new_basic_group_chat(user_ids, title, 0, self.client_().id())
                .await?;
        let failed = created
            .failed_to_add_members
            .failed_to_add_members
            .into_iter()
            .map(|member| member.user_id)
            .collect();
        Ok((created.chat_id, failed))
    }

    /// Creates a channel named `title` with the (possibly empty)
    /// `description`. Returns the id of the new chat.
    pub(crate) async fn create_channel(
        &self,
        title: String,
        description: String,
    ) -> Result<ChatId, tdlib::types::Error> {
        let tdlib::enums::Chat::Chat(chat) = tdlib::functions::create_new_supergroup_chat(
            title,
            false,
            true,
            description,
            None,
            0,
            false,
            self.client_().id(),
        )
        .await?;
        Ok(chat.id)
    }

    fn set_private_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.private_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .private_chats_notification_settings
            .replace(settings);
        self.notify_private_chats_notification_settings();
    }

    fn set_group_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.group_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .group_chats_notification_settings
            .replace(settings);
        self.notify_group_chats_notification_settings();
    }

    fn set_channel_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.channel_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .channel_chats_notification_settings
            .replace(settings);
        self.notify_channel_chats_notification_settings();
    }

    /// Downloads a file of the specified id. This will only return when the file
    /// downloading has completed or has failed.
    pub(crate) async fn download_file(
        &self,
        file_id: i32,
    ) -> Result<tdlib::types::File, tdlib::types::Error> {
        let client_id = self.client_().id();
        let result = tdlib::functions::download_file(file_id, 5, 0, 0, true, client_id).await;

        result.map(|data| {
            let tdlib::enums::File::File(file) = data;
            file
        })
    }

    /// Downloads a file of the specified id and calls a closure every time there's an update
    /// about the progress or when the download has completed.
    pub(crate) fn download_file_with_updates<F: Fn(tdlib::types::File) + 'static>(
        &self,
        file_id: i32,
        f: F,
    ) {
        let (sender, receiver) = async_channel::unbounded::<tdlib::types::File>();

        glib::spawn_future_local(async move {
            while let Ok(file) = receiver.recv().await {
                let is_downloading_active = file.local.is_downloading_active;
                f(file);

                if !is_downloading_active {
                    break;
                }
            }
        });

        let mut downloading_files = self.imp().downloading_files.borrow_mut();
        match downloading_files.entry(file_id) {
            Entry::Occupied(mut entry) => {
                entry.get_mut().push(sender);
            }
            Entry::Vacant(entry) => {
                entry.insert(vec![sender]);

                let client_id = self.client_().id();
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let result =
                            tdlib::functions::download_file(file_id, 5, 0, 0, false, client_id)
                                .await;
                        match result {
                            Ok(tdlib::enums::File::File(file)) => {
                                obj.handle_file_update(file);
                            }
                            Err(e) => {
                                log::warn!("Error downloading a file: {:?}", e);
                            }
                        }
                    }
                ));
            }
        }
    }

    pub(crate) fn cancel_download_file(&self, file_id: i32) {
        let client_id = self.client_().id();
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::cancel_download_file(file_id, false, client_id).await
            {
                log::warn!("Error canceling a file: {:?}", e);
            }
        });
    }

    fn handle_chat_position_update(
        &self,
        chat: &model::Chat,
        position: &tdlib::types::ChatPosition,
    ) {
        use tdlib::enums::ChatList::*;

        match &position.list {
            Main => {
                self.main_chat_list().update_chat_position(chat, position);
            }
            Archive => {
                self.archive_chat_list()
                    .update_chat_position(chat, position);
            }
            Folder(data) => {
                self.chat_folder_list()
                    .get_or_create(data.chat_folder_id)
                    .update_chat_position(chat, position);
            }
        }
    }

    fn handle_file_update(&self, file: tdlib::types::File) {
        let mut downloading_files = self.imp().downloading_files.borrow_mut();
        if let Entry::Occupied(mut entry) = downloading_files.entry(file.id) {
            // Keep only the senders with which it was possible to send successfully.
            // It is indeed possible that the object that created the sender and receiver and
            // attached it to the default main context has been disposed in the meantime.
            // This is problematic if it is now tried to upgrade a weak reference of this object in
            // the receiver closure.
            // It will either panic directly if `@default-panic` is used or the sender will return
            // an error in the `SyncSender::send()` function if
            // `default-return glib::Continue(false)` is used. In the latter case, the Receiver
            // will be detached from the main context, which will cause the sending to fail.
            entry
                .get_mut()
                .retain(|sender| sender.send_blocking(file.clone()).is_ok());

            if !file.local.is_downloading_active || entry.get().is_empty() {
                entry.remove();
            }
        }
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        match update {
            NewChat(data) => {
                // No need to update the chat positions here, tdlib sends
                // the correct chat positions in other updates later
                let chat = model::Chat::new(self, data.chat);
                self.imp().chats.borrow_mut().insert(chat.id(), chat);
            }
            ChatTitle(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            TrustedMiniAppBots(data) => {
                self.imp()
                    .trusted_mini_app_bots
                    .replace(data.bot_user_ids.into_iter().collect());
            }
            ChatReplyMarkup(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatPhoto(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatPermissions(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatLastMessage(ref data) => {
                let Some(chat) = self.chat_of_update(data.chat_id, &update) else {
                    return;
                };
                for position in &data.positions {
                    self.handle_chat_position_update(&chat, position);
                }
                chat.handle_update(update);
            }
            ChatPosition(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    self.handle_chat_position_update(&chat, &data.position)
                }
            }
            ChatReadInbox(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatReadOutbox(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatDraftMessage(ref data) => {
                let Some(chat) = self.chat_of_update(data.chat_id, &update) else {
                    return;
                };
                for position in &data.positions {
                    self.handle_chat_position_update(&chat, position);
                }
                chat.handle_update(update);
            }
            ChatFolders(_) => self.chat_folder_list().handle_update(update),
            ChatNotificationSettings(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatUnreadMentionCount(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatBlockList(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatMessageAutoDeleteTime(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatIsMarkedAsUnread(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ForumTopicInfo(ref data) => {
                if let Some(chat) = self.chat_of_update(data.info.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ForumTopic(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            DeleteMessages(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            ChatAction(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            MessageContent(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            MessageEdited(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            MessageInteractionInfo(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            MessageMentionRead(ref data) => {
                if let Some(chat) = self.chat_of_update(data.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            MessageSendSucceeded(ref data) => {
                if let Some(chat) = self.chat_of_update(data.message.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            NewMessage(ref data) => {
                if let Some(chat) = self.chat_of_update(data.message.chat_id, &update) {
                    chat.handle_update(update)
                }
            }
            BasicGroup(data) => {
                let mut basic_groups = self.imp().basic_groups.borrow_mut();
                match basic_groups.entry(data.basic_group.id) {
                    Entry::Occupied(entry) => entry.get().update(data.basic_group),
                    Entry::Vacant(entry) => {
                        entry.insert(model::BasicGroup::from(data.basic_group));
                    }
                }
            }
            File(update) => {
                self.handle_file_update(update.file);
            }
            ScopeNotificationSettings(update) => {
                use tdlib::enums::NotificationSettingsScope::*;

                let settings = model::BoxedScopeNotificationSettings(update.notification_settings);
                match update.scope {
                    PrivateChats => {
                        self.set_private_chats_notification_settings(settings);
                    }
                    GroupChats => {
                        self.set_group_chats_notification_settings(settings);
                    }
                    ChannelChats => {
                        self.set_channel_chats_notification_settings(settings);
                    }
                }
            }
            SecretChat(data) => {
                let mut secret_chats = self.imp().secret_chats.borrow_mut();
                match secret_chats.entry(data.secret_chat.id) {
                    Entry::Occupied(entry) => entry.get().update(data.secret_chat),
                    Entry::Vacant(entry) => {
                        entry.insert(model::SecretChat::new(
                            self.user_or_fetch(data.secret_chat.user_id),
                            data.secret_chat,
                        ));
                    }
                }
            }
            Supergroup(data) => {
                let mut supergroups = self.imp().supergroups.borrow_mut();
                match supergroups.entry(data.supergroup.id) {
                    Entry::Occupied(entry) => entry.get().update(data.supergroup),
                    Entry::Vacant(entry) => {
                        entry.insert(model::Supergroup::from(data.supergroup));
                    }
                }
            }
            UnreadChatCount(data) => {
                use tdlib::enums::ChatList::*;

                match data.chat_list {
                    Main => {
                        self.main_chat_list()
                            .set_unread_chat_count(data.unread_count);
                    }
                    Archive => {
                        self.archive_chat_list()
                            .set_unread_chat_count(data.unread_count);
                    }
                    Folder(data_) => {
                        self.chat_folder_list()
                            .get_or_create(data_.chat_folder_id)
                            .set_unread_chat_count(data.unread_count);
                    }
                }
            }
            UnreadMessageCount(data) => {
                use tdlib::enums::ChatList::*;

                match data.chat_list {
                    Main => {
                        self.main_chat_list()
                            .set_unread_message_count(data.unread_count);
                    }
                    Archive => {
                        self.archive_chat_list()
                            .set_unread_message_count(data.unread_count);
                    }
                    Folder(data_) => {
                        self.chat_folder_list()
                            .get_or_create(data_.chat_folder_id)
                            .set_unread_message_count(data.unread_count);
                    }
                }
            }
            User(data) => {
                self.upsert_user(data.user);
            }
            UserStatus(data) => match self.try_user(data.user_id) {
                Some(user) => user.update_status(data.status),
                None => log::warn!("Dropping the status of the unknown user {}", data.user_id),
            },
            UserFullInfo(data) => {
                let user = self.imp().users.borrow().get(&data.user_id).cloned();
                if let Some(user) = user {
                    user.update_full_info(data.user_full_info);
                }
            }
            _ => {}
        }
    }
}

/// The name of the kind of an update, like "updateNewMessage", without its
/// contents.
fn update_kind(update: &tdlib::enums::Update) -> String {
    let debug = format!("{update:?}");
    let name = debug.split(['(', ' ', '{']).next().unwrap_or_default();
    format!("update{name}")
}

#[cfg(test)]
mod tests {
    use tdlib::enums;
    use tdlib::types;

    use super::*;
    use crate::model::test_support::*;

    /// The id of a chat that no `updateNewChat` introduced.
    const UNKNOWN: ChatId = -1_001_370_000_137;

    /// Updates about a chat the session does not know are dropped instead of
    /// panicking in the main loop.
    #[test]
    fn updates_of_an_unknown_chat_are_dropped() {
        isolated(|| {
            let session = session();
            session.handle_update(enums::Update::ChatTitle(types::UpdateChatTitle {
                chat_id: UNKNOWN,
                title: "Gone".to_owned(),
            }));
            session.handle_update(enums::Update::ChatPosition(types::UpdateChatPosition {
                chat_id: UNKNOWN,
                position: types::ChatPosition {
                    list: enums::ChatList::Main,
                    order: 137,
                    is_pinned: false,
                    source: None,
                },
            }));
            new_message(&session, message(UNKNOWN, 1, DAY, 0, text("lost")));
            assert!(session.try_chat(UNKNOWN).is_none());
        });
    }

    /// A message whose sender chat or forward origin is not known yet (a reply
    /// of TDLib can overtake the `updateNewChat` of these chats) is still
    /// built: the sender falls back to the chat of the message, the origin to
    /// the author signature.
    #[test]
    fn messages_referring_to_an_unknown_chat_are_built() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);

            let mut td_message = message(ME, 1, DAY, 0, text("forwarded"));
            td_message.sender_id =
                enums::MessageSender::Chat(types::MessageSenderChat { chat_id: UNKNOWN });
            td_message.forward_info = Some(types::MessageForwardInfo {
                origin: enums::MessageOrigin::Channel(types::MessageOriginChannel {
                    chat_id: UNKNOWN,
                    message_id: 137,
                    author_signature: "Author".to_owned(),
                }),
                date: DAY - 60,
                source: None,
                public_service_announcement_type: String::new(),
            });
            let built = model::Message::new(&chat, td_message);

            assert!(matches!(built.sender(), model::MessageSender::Chat(c) if c == chat));
            assert!(matches!(
                built.forward_info().unwrap().origin(),
                model::MessageForwardOrigin::HiddenUser { sender_name } if sender_name == "Author"
            ));

            let mut td_message = message(ME, 2, DAY, 0, text("forwarded"));
            td_message.forward_info = Some(types::MessageForwardInfo {
                origin: enums::MessageOrigin::Chat(types::MessageOriginChat {
                    sender_chat_id: UNKNOWN,
                    author_signature: String::new(),
                }),
                date: DAY - 60,
                source: None,
                public_service_announcement_type: String::new(),
            });
            let built = model::Message::new(&chat, td_message);
            assert!(matches!(
                built.forward_info().unwrap().origin(),
                model::MessageForwardOrigin::HiddenUser { .. }
            ));
        });
    }

    #[test]
    fn dropped_updates_are_logged_without_their_contents() {
        let update = enums::Update::ChatTitle(types::UpdateChatTitle {
            chat_id: UNKNOWN,
            title: "a private title".to_owned(),
        });
        assert_eq!(update_kind(&update), "updateChatTitle");
    }

    /// The id of a user that no `updateUser` introduced.
    const UNKNOWN_USER: UserId = 1_370_000_137;

    /// A message of a sender that is not loaded yet (results of
    /// getChatHistory can name one) is built with a placeholder user, which
    /// is fetched meanwhile.
    #[test]
    fn messages_of_an_unknown_sender_are_built() {
        isolated(|| {
            let session = session();
            let chat = add_chat(&session, ME);

            let mut td_message = message(ME, 1, DAY, 0, text("hello"));
            td_message.sender_id = enums::MessageSender::User(types::MessageSenderUser {
                user_id: UNKNOWN_USER,
            });
            let built = model::Message::new(&chat, td_message);

            assert!(
                matches!(built.sender(), model::MessageSender::User(u) if u.id() == UNKNOWN_USER)
            );
            assert!(session.try_user(UNKNOWN_USER).is_some());

            // A status of a user that is not known is dropped, and a private
            // chat with such a user gets a placeholder.
            session.handle_update(enums::Update::UserStatus(types::UpdateUserStatus {
                user_id: UNKNOWN_USER + 2,
                status: enums::UserStatus::Empty,
            }));
            add_private_chat(&session, UNKNOWN_USER + 3, UNKNOWN_USER + 3, "Not loaded");
            assert!(session.try_user(UNKNOWN_USER + 3).is_some());

            // The same for the original sender of a forwarded message.
            let mut td_message = message(ME, 2, DAY, 0, text("forwarded"));
            td_message.forward_info = forwarded_from(UNKNOWN_USER + 1);
            let built = model::Message::new(&chat, td_message);
            assert!(matches!(
                built.forward_info().unwrap().origin(),
                model::MessageForwardOrigin::User(u) if u.id() == UNKNOWN_USER + 1
            ));
        });
    }
}
