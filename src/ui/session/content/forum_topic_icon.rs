//! The icon of a forum topic: the custom emoji the topic was given, or an
//! avatar with the initials of its name when it has none.

use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::glib;

use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ForumTopicIcon {
        pub(super) topic: RefCell<Option<model::ForumTopic>>,
        pub(super) binding: RefCell<Option<glib::Binding>>,
        pub(super) handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) size: Cell<i32>,
        /// The custom emoji shown, 0 for the avatar.
        pub(super) emoji_id: Cell<i64>,
        pub(super) stack: gtk::Stack,
        pub(super) avatar: adw::Avatar,
        pub(super) emoji: adw::Bin,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicIcon {
        const NAME: &'static str = "PaplForumTopicIcon";
        type Type = super::ForumTopicIcon;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for ForumTopicIcon {
        fn constructed(&self) {
            self.parent_constructed();

            self.avatar.set_show_initials(true);
            self.stack.add_named(&self.avatar, Some("avatar"));
            self.stack.add_named(&self.emoji, Some("emoji"));
            self.stack.set_valign(gtk::Align::Center);
            self.stack.set_halign(gtk::Align::Center);
            // The sticker of the emoji expands; the icon keeps its size.
            self.obj().set_hexpand(false);
            self.obj().set_vexpand(false);
            self.obj().set_child(Some(&self.stack));
        }
    }

    impl WidgetImpl for ForumTopicIcon {}
    impl BinImpl for ForumTopicIcon {}
}

glib::wrapper! {
    /// The icon of a forum topic, of a fixed size.
    pub(crate) struct ForumTopicIcon(ObjectSubclass<imp::ForumTopicIcon>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ForumTopicIcon {
    pub(crate) fn new(size: i32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().size.set(size);
        obj.imp().avatar.set_size(size);
        obj.imp().emoji.set_size_request(size, size);
        obj
    }

    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.borrow().clone()
    }

    pub(crate) fn set_topic(&self, topic: Option<&model::ForumTopic>) {
        let imp = self.imp();
        if let Some(binding) = imp.binding.take() {
            binding.unbind();
        }
        if let (Some(old), Some(handler)) = (self.topic(), imp.handler.take()) {
            old.disconnect(handler);
        }

        if let Some(topic) = topic {
            imp.binding.replace(Some(
                topic
                    .bind_property("name", &imp.avatar, "text")
                    .sync_create()
                    .build(),
            ));
            imp.handler
                .replace(Some(topic.connect_icon_custom_emoji_id_notify(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.update_icon()
                ))));
        }

        imp.topic.replace(topic.cloned());
        self.update_icon();
    }

    /// Whether the topic is shown with its custom emoji.
    #[cfg(test)]
    pub(crate) fn shows_emoji(&self) -> bool {
        self.imp().emoji_id.get() != 0
    }

    fn update_icon(&self) {
        let imp = self.imp();
        let topic = self.topic();
        let id = topic
            .as_ref()
            .map_or(0, model::ForumTopic::icon_custom_emoji_id);
        if id == imp.emoji_id.get() {
            return;
        }
        imp.emoji_id.set(id);

        if id == 0 {
            imp.emoji.set_child(None::<&gtk::Widget>);
            imp.stack.set_visible_child(&imp.avatar);
        } else {
            let session = topic
                .and_then(|topic| topic.chat())
                .and_then(|chat| chat.session());
            imp.emoji.set_child(Some(&super::message_row::custom_emoji(
                id,
                session,
                imp.size.get(),
            )));
            imp.stack.set_visible_child(&imp.emoji);
        }
    }
}

/// The checks of the topic icon that need GTK, see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    use crate::model::test_support::*;

    isolated(|| {
        let session = session();
        let chat = add_forum_chat(&session, -100);
        let topics = chat.forum_topics().unwrap();
        let news = topics
            .upsert(forum_topic(-100, 2, "News", 20, false))
            .unwrap();

        let icon = ForumTopicIcon::new(32);
        icon.set_topic(Some(&news));
        assert!(!icon.shows_emoji());
        assert_eq!(icon.imp().avatar.text().unwrap(), "News");

        // A topic given a custom emoji shows it, and the avatar again
        // once the emoji is removed.
        let mut td_topic = forum_topic(-100, 2, "News", 20, false);
        td_topic.info.icon.custom_emoji_id = 137;
        topics.upsert(td_topic.clone());
        assert!(icon.shows_emoji());
        assert_eq!(
            icon.imp().stack.visible_child().as_ref(),
            Some(icon.imp().emoji.upcast_ref())
        );
        td_topic.info.icon.custom_emoji_id = 0;
        topics.upsert(td_topic);
        assert!(!icon.shows_emoji());

        icon.set_topic(None);
    });
}
