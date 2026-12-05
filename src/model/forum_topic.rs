//! The topics of a forum supergroup.
//!
//! A forum is a supergroup whose messages are split into topics, which the
//! official clients show as separate conversations. Every message of a forum
//! belongs to one topic, and the "General" topic collects the messages that
//! were not sent to another one.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use gio::prelude::*;
use gio::subclass::prelude::*;
use glib::Properties;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::types::MessageId;

/// The number of topics requested at once.
const PAGE_SIZE: i32 = 100;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ForumTopic)]
    pub(crate) struct ForumTopic {
        #[property(get, set, construct_only)]
        pub(super) chat: glib::WeakRef<model::Chat>,
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<i32>,
        #[property(get)]
        pub(super) name: RefCell<String>,
        /// The color of the icon of the topic, in the RGB24 format.
        #[property(get)]
        pub(super) icon_color: Cell<i32>,
        /// The custom emoji of the icon of the topic, 0 if it has none.
        #[property(get)]
        pub(super) icon_custom_emoji_id: Cell<i64>,
        #[property(get)]
        pub(super) is_general: Cell<bool>,
        #[property(get)]
        pub(super) is_closed: Cell<bool>,
        #[property(get)]
        pub(super) is_hidden: Cell<bool>,
        #[property(get)]
        pub(super) is_pinned: Cell<bool>,
        /// The position of the topic in the list: the topics are sorted by
        /// descending order.
        #[property(get)]
        pub(super) order: Cell<i64>,
        #[property(get)]
        pub(super) unread_count: Cell<i32>,
        #[property(get)]
        pub(super) unread_mention_count: Cell<i32>,
        #[property(get)]
        pub(super) last_read_inbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) last_read_outbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) last_message: RefCell<Option<model::Message>>,
        #[property(get)]
        pub(super) draft_message: RefCell<Option<model::BoxedDraftMessage>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopic {
        const NAME: &'static str = "ForumTopic";
        type Type = super::ForumTopic;
    }

    #[glib::derived_properties]
    impl ObjectImpl for ForumTopic {}
}

glib::wrapper! {
    pub(crate) struct ForumTopic(ObjectSubclass<imp::ForumTopic>);
}

impl ForumTopic {
    pub(crate) fn new(chat: &model::Chat, td_topic: tdlib::types::ForumTopic) -> Self {
        let obj: Self = glib::Object::builder()
            .property("chat", chat)
            .property("id", td_topic.info.forum_topic_id)
            .build();
        obj.update(td_topic);
        obj
    }

    /// The topic of the messages of this topic in TDLib requests.
    pub(crate) fn message_topic(&self) -> tdlib::enums::MessageTopic {
        tdlib::enums::MessageTopic::Forum(tdlib::types::MessageTopicForum {
            forum_topic_id: self.id(),
        })
    }

    /// Whether `message` belongs to this topic.
    ///
    /// The messages that are not sent to a topic belong to the General one.
    pub(crate) fn contains(&self, message: &model::Message) -> bool {
        let topic_id = message.topic_id();
        topic_id == self.id() || (topic_id == 0 && self.is_general())
    }

    /// Replaces the state of the topic with the one of `td_topic`.
    pub(crate) fn update(&self, td_topic: tdlib::types::ForumTopic) {
        self.update_info(td_topic.info);

        let last_message = td_topic.last_message.and_then(|message| {
            let chat = self.chat()?;
            Some(chat.insert_message(message))
        });
        if self.last_message() != last_message {
            self.imp().last_message.replace(last_message);
            self.notify_last_message();
        }

        self.set_order(td_topic.order);
        self.set_unread_count(td_topic.unread_count);
        self.set_read_state(
            td_topic.is_pinned,
            td_topic.last_read_inbox_message_id,
            td_topic.last_read_outbox_message_id,
            td_topic.unread_mention_count,
            td_topic.draft_message,
        );
    }

    /// Updates the name, icon and flags of the topic.
    pub(crate) fn update_info(&self, info: tdlib::types::ForumTopicInfo) {
        let imp = self.imp();

        if *imp.name.borrow() != info.name {
            imp.name.replace(info.name);
            self.notify_name();
        }
        if self.icon_color() != info.icon.color {
            imp.icon_color.set(info.icon.color);
            self.notify_icon_color();
        }
        if self.icon_custom_emoji_id() != info.icon.custom_emoji_id {
            imp.icon_custom_emoji_id.set(info.icon.custom_emoji_id);
            self.notify_icon_custom_emoji_id();
        }
        if self.is_general() != info.is_general {
            imp.is_general.set(info.is_general);
            self.notify_is_general();
        }
        if self.is_closed() != info.is_closed {
            imp.is_closed.set(info.is_closed);
            self.notify_is_closed();
        }
        if self.is_hidden() != info.is_hidden {
            imp.is_hidden.set(info.is_hidden);
            self.notify_is_hidden();
        }
    }

    /// Applies an `updateForumTopic`. It carries no unread count, which is
    /// refreshed by the topic list (see [`ForumTopicList::handle_update`]).
    pub(crate) fn handle_update(&self, update: tdlib::types::UpdateForumTopic) {
        self.set_read_state(
            update.is_pinned,
            update.last_read_inbox_message_id,
            update.last_read_outbox_message_id,
            update.unread_mention_count,
            update.draft_message,
        );
    }

    fn set_read_state(
        &self,
        is_pinned: bool,
        last_read_inbox_message_id: MessageId,
        last_read_outbox_message_id: MessageId,
        unread_mention_count: i32,
        draft_message: Option<tdlib::types::DraftMessage>,
    ) {
        let imp = self.imp();

        if self.is_pinned() != is_pinned {
            imp.is_pinned.set(is_pinned);
            self.notify_is_pinned();
        }
        if self.last_read_inbox_message_id() != last_read_inbox_message_id {
            imp.last_read_inbox_message_id
                .set(last_read_inbox_message_id);
            self.notify_last_read_inbox_message_id();
        }
        if self.last_read_outbox_message_id() != last_read_outbox_message_id {
            imp.last_read_outbox_message_id
                .set(last_read_outbox_message_id);
            self.notify_last_read_outbox_message_id();
        }
        if self.unread_mention_count() != unread_mention_count {
            imp.unread_mention_count.set(unread_mention_count);
            self.notify_unread_mention_count();
        }
        let draft_message = draft_message.map(model::BoxedDraftMessage);
        if self.draft_message() != draft_message {
            imp.draft_message.replace(draft_message);
            self.notify_draft_message();
        }
    }

    fn set_order(&self, order: i64) {
        if self.order() != order {
            self.imp().order.set(order);
            self.notify_order();
        }
    }

    fn set_unread_count(&self, unread_count: i32) {
        if self.unread_count() != unread_count {
            self.imp().unread_count.set(unread_count);
            self.notify_unread_count();
        }
    }
}

/// Whether `a` comes before `b` in the topic list.
fn sorts_before(a: &ForumTopic, b: &ForumTopic) -> bool {
    (a.order(), a.id()) > (b.order(), b.id())
}

mod list_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ForumTopicList {
        pub(super) chat: glib::WeakRef<model::Chat>,
        /// The topics, sorted by descending order.
        pub(super) list: RefCell<Vec<ForumTopic>>,
        pub(super) is_loading: Cell<bool>,
        pub(super) has_more: Cell<bool>,
        pub(super) next_offset: Cell<(i32, MessageId, i32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicList {
        const NAME: &'static str = "ForumTopicList";
        type Type = super::ForumTopicList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ForumTopicList {}

    impl ListModelImpl for ForumTopicList {
        fn item_type(&self) -> glib::Type {
            ForumTopic::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(|topic| topic.clone().upcast())
        }
    }
}

glib::wrapper! {
    /// The topics of a forum, sorted as in the official clients. They are
    /// fetched page by page with [`ForumTopicList::load_more`].
    pub(crate) struct ForumTopicList(ObjectSubclass<list_imp::ForumTopicList>)
        @implements gio::ListModel;
}

impl ForumTopicList {
    pub(crate) fn new(chat: &model::Chat) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().chat.set(Some(chat));
        obj.imp().has_more.set(true);
        obj
    }

    /// The topic with the id `id`, if it was loaded.
    pub(crate) fn topic(&self, id: i32) -> Option<ForumTopic> {
        self.imp()
            .list
            .borrow()
            .iter()
            .find(|topic| topic.id() == id)
            .cloned()
    }

    /// The loaded topic that `message` belongs to.
    pub(crate) fn topic_of_message(&self, message: &model::Message) -> Option<ForumTopic> {
        self.imp()
            .list
            .borrow()
            .iter()
            .find(|topic| topic.contains(message))
            .cloned()
    }

    pub(crate) fn has_more(&self) -> bool {
        self.imp().has_more.get()
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.imp().is_loading.get()
    }

    /// Loads the next page of topics. Returns whether more topics can be
    /// loaded.
    pub(crate) async fn load_more(&self) -> Result<bool, tdlib::types::Error> {
        let imp = self.imp();

        if !imp.has_more.get() || imp.is_loading.get() {
            return Ok(imp.has_more.get());
        }
        let Some(chat) = imp.chat.upgrade() else {
            return Ok(false);
        };
        let client_id = chat.client_id()?;
        let (offset_date, offset_message_id, offset_topic_id) = imp.next_offset.get();

        imp.is_loading.set(true);
        let result = tdlib::functions::get_forum_topics(
            chat.id(),
            String::new(),
            0,
            false,
            false,
            offset_date,
            offset_message_id,
            offset_topic_id,
            PAGE_SIZE,
            client_id,
        )
        .await;
        imp.is_loading.set(false);

        let tdlib::enums::ForumTopics::ForumTopics(page) = result?;

        imp.next_offset.set((
            page.next_offset_date,
            page.next_offset_message_id,
            page.next_offset_forum_topic_id,
        ));
        let has_more = !page.topics.is_empty()
            && (page.next_offset_date != 0
                || page.next_offset_message_id != 0
                || page.next_offset_forum_topic_id != 0);
        imp.has_more.set(has_more);

        for td_topic in page.topics {
            self.upsert(td_topic);
        }

        Ok(has_more)
    }

    /// Adds the topic, or updates it when it is already in the list, and
    /// keeps the list sorted.
    pub(crate) fn upsert(&self, td_topic: tdlib::types::ForumTopic) -> Option<ForumTopic> {
        let imp = self.imp();
        let chat = imp.chat.upgrade()?;

        let id = td_topic.info.forum_topic_id;
        let position = imp.list.borrow().iter().position(|t| t.id() == id);

        let topic = match position {
            Some(position) => {
                let topic = imp.list.borrow_mut().remove(position);
                topic.update(td_topic);
                self.insert_sorted(topic.clone(), Some(position as u32));
                topic
            }
            None => {
                let topic = ForumTopic::new(&chat, td_topic);
                self.insert_sorted(topic.clone(), None);
                topic
            }
        };

        Some(topic)
    }

    /// Inserts `topic` at its sorted position. `removed_from` is the position
    /// that the topic was just removed from, without notifying it yet.
    fn insert_sorted(&self, topic: ForumTopic, removed_from: Option<u32>) {
        let imp = self.imp();

        let position = {
            let list = imp.list.borrow();
            list.iter()
                .position(|other| sorts_before(&topic, other))
                .unwrap_or(list.len()) as u32
        };
        imp.list.borrow_mut().insert(position as usize, topic);

        match removed_from {
            Some(old) if old == position => {}
            // The list is already in its final state, so the move is told
            // as one change of the range between both positions: two signals
            // would describe a list that never existed, which list views
            // don't survive.
            Some(old) => {
                let start = old.min(position);
                let n_items = old.abs_diff(position) + 1;
                self.items_changed(start, n_items, n_items);
            }
            None => self.items_changed(position, 0, 1),
        }
    }

    fn remove(&self, id: i32) {
        let imp = self.imp();
        let position = imp.list.borrow().iter().position(|t| t.id() == id);
        if let Some(position) = position {
            imp.list.borrow_mut().remove(position);
            self.items_changed(position as u32, 1, 0);
        }
    }

    /// Fetches the topic with the id `id` again, e.g. after a new message,
    /// as TDLib doesn't send updates of the unread count and the order of
    /// the topics.
    pub(crate) fn refresh(&self, id: i32) {
        let Some(chat) = self.imp().chat.upgrade() else {
            return;
        };
        let Ok(client_id) = chat.client_id() else {
            return;
        };
        let chat_id = chat.id();
        let obj = self.downgrade();

        crate::utils::spawn(async move {
            let result = tdlib::functions::get_forum_topic(chat_id, id, client_id).await;
            let Some(obj) = obj.upgrade() else {
                return;
            };
            match result {
                Ok(tdlib::enums::ForumTopic::ForumTopic(topic)) => {
                    obj.upsert(topic);
                }
                // The topic was deleted.
                Err(e) if e.code == 400 => obj.remove(id),
                Err(e) => log::warn!("Couldn't refresh the forum topic {id}: {e:?}"),
            }
        });
    }

    /// Fetches the topic with the id `id` and adds it to the list.
    pub(crate) async fn fetch(&self, id: i32) -> Result<ForumTopic, tdlib::types::Error> {
        let not_found = || tdlib::types::Error {
            code: 404,
            message: format!("The forum topic {id} is gone"),
        };
        let chat = self.imp().chat.upgrade().ok_or_else(not_found)?;
        let client_id = chat.client_id()?;

        let tdlib::enums::ForumTopic::ForumTopic(topic) =
            tdlib::functions::get_forum_topic(chat.id(), id, client_id).await?;
        self.upsert(topic).ok_or_else(not_found)
    }

    /// The topic of `message`, which is fetched if it isn't loaded yet.
    pub(crate) async fn fetch_topic_of_message(
        &self,
        message: &model::Message,
    ) -> Result<ForumTopic, tdlib::types::Error> {
        if let Some(topic) = self.topic_of_message(message) {
            return Ok(topic);
        }
        if message.topic_id() != 0 {
            return self.fetch(message.topic_id()).await;
        }
        // The General topic is found among the loaded topics.
        while self.has_more() {
            self.load_more().await?;
            if let Some(topic) = self.topic_of_message(message) {
                return Ok(topic);
            }
        }
        Err(tdlib::types::Error {
            code: 404,
            message: "The forum has no General topic".to_owned(),
        })
    }

    /// Refreshes the topic of a new, sent or deleted message.
    pub(crate) fn handle_message(&self, message: &model::Message) {
        let id = match message.topic_id() {
            0 => self
                .imp()
                .list
                .borrow()
                .iter()
                .find(|t| t.is_general())
                .map(|t| t.id()),
            id => Some(id),
        };
        if let Some(id) = id {
            self.refresh(id);
        }
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update;

        match update {
            Update::ForumTopicInfo(update) => {
                let id = update.info.forum_topic_id;
                match self.topic(id) {
                    Some(topic) => topic.update_info(update.info),
                    // A new topic was created.
                    None => self.refresh(id),
                }
            }
            Update::ForumTopic(update) => {
                let id = update.forum_topic_id;
                match self.topic(id) {
                    Some(topic) => {
                        let was_pinned = topic.is_pinned();
                        let last_read = topic.last_read_inbox_message_id();
                        let is_pinned = update.is_pinned;
                        let read = update.last_read_inbox_message_id;
                        topic.handle_update(update);
                        // The order and the unread count of the topic are
                        // not part of the update.
                        if was_pinned != is_pinned || last_read != read {
                            self.refresh(id);
                        }
                    }
                    None => self.refresh(id),
                }
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn set_has_more(&self, has_more: bool) {
        self.imp().has_more.set(has_more);
    }
}

#[cfg(test)]
mod tests {
    use tdlib::types;

    use super::*;
    use crate::model::test_support::*;

    #[test]
    fn topics_are_sorted_by_order_and_resorted_on_update() {
        isolated(|| {
            let session = session();
            let chat = add_forum_chat(&session, -100);
            let list = chat.forum_topics().unwrap();

            list.upsert(forum_topic(-100, 1, "General", 10, true));
            list.upsert(forum_topic(-100, 2, "News", 30, false));
            list.upsert(forum_topic(-100, 3, "Off-topic", 20, false));

            let names = |list: &ForumTopicList| -> Vec<String> {
                (0..list.n_items())
                    .map(|i| list.item(i).and_downcast::<ForumTopic>().unwrap().name())
                    .collect()
            };
            assert_eq!(names(&list), ["News", "Off-topic", "General"]);

            // A copy that follows the signals of the list, as list views do.
            let mirror = std::rc::Rc::new(std::cell::RefCell::new(names(&list)));
            list.connect_items_changed(glib::clone!(
                #[strong]
                mirror,
                move |list, position, removed, added| {
                    let (position, removed) = (position as usize, removed as usize);
                    let added = (position..position + added as usize).map(|i| {
                        list.item(i as u32)
                            .and_downcast::<ForumTopic>()
                            .unwrap()
                            .name()
                    });
                    mirror
                        .borrow_mut()
                        .splice(position..position + removed, added.collect::<Vec<_>>());
                }
            ));

            // A new message moves the topic up.
            list.upsert(forum_topic(-100, 1, "General", 40, true));
            assert_eq!(names(&list), ["General", "News", "Off-topic"]);
            assert_eq!(list.n_items(), 3);
            assert_eq!(*mirror.borrow(), names(&list));

            // And an older one moves it down.
            list.upsert(forum_topic(-100, 1, "General", 25, true));
            assert_eq!(names(&list), ["News", "General", "Off-topic"]);
            assert_eq!(*mirror.borrow(), names(&list));
        });
    }

    #[test]
    fn info_updates_rename_topics() {
        isolated(|| {
            let session = session();
            let chat = add_forum_chat(&session, -100);
            let list = chat.forum_topics().unwrap();
            let topic = list
                .upsert(forum_topic(-100, 2, "News", 30, false))
                .unwrap();

            let mut info = forum_topic(-100, 2, "Announcements", 30, false).info;
            info.is_closed = true;
            session.handle_update(tdlib::enums::Update::ForumTopicInfo(
                types::UpdateForumTopicInfo { info },
            ));

            assert_eq!(topic.name(), "Announcements");
            assert!(topic.is_closed());
        });
    }

    #[test]
    fn messages_without_a_topic_belong_to_general() {
        isolated(|| {
            let session = session();
            let chat = add_forum_chat(&session, -100);
            let list = chat.forum_topics().unwrap();
            let general = list
                .upsert(forum_topic(-100, 1, "General", 10, true))
                .unwrap();
            let news = list
                .upsert(forum_topic(-100, 2, "News", 30, false))
                .unwrap();

            let plain = model::Message::new(&chat, message(-100, 1, DAY, 0, text("a")));
            let in_news = model::Message::new(&chat, topic_message(-100, 2, 2, "b"));

            assert!(general.contains(&plain));
            assert!(!news.contains(&plain));
            assert!(news.contains(&in_news));
            assert!(!general.contains(&in_news));
            assert_eq!(list.topic_of_message(&in_news), Some(news));
        });
    }
}
