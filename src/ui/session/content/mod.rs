mod background;
mod bot_keyboard;
mod chat_action_bar;
mod chat_history;
mod chat_history_row;
mod chat_info_window;
mod chat_picker_dialog;
mod event_row;
mod forum_topic_icon;
mod forum_topics_bar;
mod forum_topics_view;
mod media_viewer;
mod media_viewer_page;
mod message_row;
mod message_selection;
pub(crate) mod mini_app;
mod send_media_window;
pub(crate) mod telegram_link;

use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::glib;
use gtk::CompositeTemplate;

pub(crate) use self::background::Background;
pub(crate) use self::chat_action_bar::ChatActionBar;
pub(crate) use self::chat_history::ChatHistory;
pub(crate) use self::chat_history_row::ChatHistoryRow;
pub(crate) use self::chat_info_window::ChatInfoWindow;
pub(crate) use self::chat_picker_dialog::ChatPickerDialog;
pub(crate) use self::event_row::EventRow;
pub(crate) use self::forum_topics_bar::ForumTopicsBar;
pub(crate) use self::forum_topics_view::ForumTopicsView;
pub(crate) use self::media_viewer::MediaViewer;
pub(crate) use self::media_viewer::ViewerEntry;
pub(crate) use self::media_viewer::ViewerItem;
pub(crate) use self::message_row::MediaAlbumGrid;
pub(crate) use self::message_row::MediaDownloadButton;
pub(crate) use self::message_row::MediaPhotoTile;
pub(crate) use self::message_row::MediaPicture;
pub(crate) use self::message_row::MediaThumbnail;
pub(crate) use self::message_row::MediaVideoTile;
pub(crate) use self::message_row::MessageBase;
pub(crate) use self::message_row::MessageBaseExt;
pub(crate) use self::message_row::MessageBaseImpl;
pub(crate) use self::message_row::MessageBubble;
pub(crate) use self::message_row::MessageDocument;
pub(crate) use self::message_row::MessageDocumentStatusIndicator;
pub(crate) use self::message_row::MessageIndicators;
pub(crate) use self::message_row::MessageLabel;
pub(crate) use self::message_row::MessageLocation;
pub(crate) use self::message_row::MessageMediaAlbum;
pub(crate) use self::message_row::MessagePhoto;
pub(crate) use self::message_row::MessageReactions;
pub(crate) use self::message_row::MessageReply;
pub(crate) use self::message_row::MessageSticker;
pub(crate) use self::message_row::MessageText;
pub(crate) use self::message_row::MessageVenue;
pub(crate) use self::message_row::MessageVideo;
pub(crate) use self::message_row::MessageVoiceNote;
pub(crate) use self::message_row::QuickReactions;
pub(crate) use self::message_row::ReactionsChooser;
pub(crate) use self::message_row::Row as MessageRow;
pub(crate) use self::message_selection::MessageSelection;
pub(crate) use self::send_media_window::SendMediaWindow;
use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/mod.ui")]
    pub(crate) struct Content {
        pub(super) chat: glib::WeakRef<model::Chat>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) unselected_chat_view: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub(super) navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub(super) topics_page: TemplateChild<adw::NavigationPage>,
        #[template_child]
        pub(super) history_page: TemplateChild<adw::NavigationPage>,
        #[template_child]
        pub(super) forum_topics_view: TemplateChild<ForumTopicsView>,
        #[template_child]
        pub(super) chat_history: TemplateChild<ChatHistory>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Content {
        const NAME: &'static str = "Content";
        type Type = super::Content;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[gtk::template_callbacks]
    impl Content {
        #[template_callback]
        fn on_topic_activated(&self, topic: &model::ForumTopic) {
            self.obj().open_topic(topic);
        }

        /// Going back from the messages of a topic shows the topic list.
        #[template_callback]
        fn on_navigation_popped(&self, page: &adw::NavigationPage) {
            if page == &*self.history_page {
                self.chat_history.set_topic(None);
            }
        }
    }

    impl ObjectImpl for Content {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Chat>("chat")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "chat" => {
                    let chat = value.get().unwrap();
                    obj.set_chat(chat);
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "chat" => obj.chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            self.chat_history.connect_notify_local(
                Some("topic"),
                glib::clone!(
                    #[weak]
                    obj,
                    move |_, _| obj.on_topic_changed()
                ),
            );
        }
    }

    impl WidgetImpl for Content {}
    impl BinImpl for Content {}
}

glib::wrapper! {
    pub(crate) struct Content(ObjectSubclass<imp::Content>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Content {
    fn default() -> Self {
        Self::new()
    }
}

impl Content {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn handle_paste_action(&self) {
        self.imp().chat_history.handle_paste_action();
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat_open(&self, open: bool) {
        self.imp().chat_history.set_chat_open(open);
    }

    /// Leaves the selection mode of the chat history.
    pub(crate) fn clear_selection(&self) {
        self.imp().chat_history.selection().clear();
    }

    fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }

        let imp = self.imp();
        if chat.is_some() {
            imp.stack.set_visible_child(&imp.navigation_view.get());
        } else {
            imp.stack.set_visible_child(&imp.unselected_chat_view.get());
        }

        imp.chat.set(chat);

        // The chat history is bound to the chat, see the template.
        self.notify("chat");

        let is_forum = chat.is_some_and(model::Chat::is_forum);
        imp.forum_topics_view
            .set_chat(if is_forum { chat } else { None });
        let root = if is_forum {
            &imp.topics_page
        } else {
            &imp.history_page
        };
        imp.navigation_view.replace(&[root.get()]);

        // The messages are typed right away, as in the official clients; a
        // forum shows its topics first.
        if chat.is_some() && !is_forum {
            imp.chat_history.focus_composer();
        }
    }

    /// Shows the messages of the forum topic `topic` of the current chat.
    pub(crate) fn open_topic(&self, topic: &model::ForumTopic) {
        let imp = self.imp();
        if topic.chat() != self.chat() {
            return;
        }

        imp.chat_history.set_topic(Some(topic));
    }

    /// Shows the messages of the topic that the chat history switched to,
    /// e.g. when jumping to a message of another topic.
    fn on_topic_changed(&self) {
        let imp = self.imp();
        let Some(topic) = imp.chat_history.topic() else {
            return;
        };

        imp.history_page.set_title(&topic.name());
        if imp.navigation_view.visible_page().as_ref() != Some(&*imp.history_page) {
            imp.navigation_view.push(&*imp.history_page);
        }
        imp.chat_history.focus_composer();
    }
}

/// The checks of the chat widgets that need GTK, see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_checks() {
    message_row::gtk_checks();
    bot_keyboard::gtk_check();
    mini_app::gtk_check();
    chat_info_window::gtk_check();
    media_viewer_page::gtk_check();
    media_viewer::gtk_check();
    chat_history::gtk_check();
    forum_topics_view::gtk_check();
    forum_topics_bar::gtk_check();
    forum_topic_icon::gtk_check();
    chat_action_bar::gtk_check();
    message_selection::gtk_check();
    chat_picker_dialog::gtk_check();
}
