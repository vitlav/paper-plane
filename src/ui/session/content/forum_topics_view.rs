//! The list of the topics of a forum supergroup, which is shown instead of
//! the chat history when a forum is selected. Activating a topic opens its
//! messages, as if it was a chat of its own.

use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::model;
use crate::strings;
use crate::utils;

use super::forum_topic_icon::ForumTopicIcon;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/forum_topics_view.ui")]
    pub(crate) struct ForumTopicsView {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topics: RefCell<Option<model::ForumTopicList>>,
        pub(super) handlers: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
        pub(super) title_binding: RefCell<Option<glib::Binding>>,
        #[template_child]
        pub(super) window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicsView {
        const NAME: &'static str = "PaplForumTopicsView";
        type Type = super::ForumTopicsView;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            ForumTopicRow::ensure_type();
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[gtk::template_callbacks]
    impl ForumTopicsView {
        #[template_callback]
        pub(super) fn on_list_view_activated(&self, position: u32) {
            let topic = self
                .list_view
                .model()
                .and_then(|model| model.item(position))
                .and_downcast::<model::ForumTopic>();
            if let Some(topic) = topic {
                self.obj().emit_by_name::<()>("topic-activated", &[&topic]);
            }
        }
    }

    impl ObjectImpl for ForumTopicsView {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("topic-activated")
                    .param_types([model::ForumTopic::static_type()])
                    .build()]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Chat>("chat")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.obj().set_chat(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(|_, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                list_item.set_child(Some(&ForumTopicRow::default()));
            });
            factory.connect_bind(|_, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                let row = list_item.child().and_downcast::<ForumTopicRow>().unwrap();
                row.set_topic(list_item.item().and_downcast::<model::ForumTopic>());
            });
            factory.connect_unbind(|_, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                if let Some(row) = list_item.child().and_downcast::<ForumTopicRow>() {
                    row.set_topic(None);
                }
            });
            self.list_view.set_factory(Some(&factory));

            // More topics are loaded when the end of the list is reached.
            self.scrolled_window.connect_edge_reached(clone!(
                #[weak(rename_to = obj)]
                self.obj(),
                move |_, position| {
                    if position == gtk::PositionType::Bottom {
                        obj.load_more();
                    }
                }
            ));
        }

        fn dispose(&self) {
            self.obj().disconnect_handlers();
        }
    }

    impl WidgetImpl for ForumTopicsView {}
    impl BinImpl for ForumTopicsView {}
}

glib::wrapper! {
    pub(crate) struct ForumTopicsView(ObjectSubclass<imp::ForumTopicsView>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ForumTopicsView {
    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }
        let imp = self.imp();

        self.disconnect_handlers();

        let topics = chat.and_then(model::Chat::forum_topics);
        imp.list_view.set_model(
            topics
                .as_ref()
                .map(|topics| gtk::NoSelection::new(Some(topics.clone())))
                .as_ref(),
        );
        imp.topics.replace(topics.clone());

        if let Some(chat) = chat {
            let binding = chat
                .bind_property("title", &*imp.window_title, "title")
                .sync_create()
                .build();
            imp.title_binding.replace(Some(binding));
        }

        if let Some(topics) = topics {
            let handler = topics.connect_items_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _, _, _| obj.update_stack()
            ));
            imp.handlers.borrow_mut().push((topics.upcast(), handler));
        }

        imp.chat.set(chat);
        self.update_stack();
        self.load_more();

        self.notify("chat");
    }

    fn disconnect_handlers(&self) {
        for (object, handler) in self.imp().handlers.take() {
            object.disconnect(handler);
        }
        if let Some(binding) = self.imp().title_binding.take() {
            binding.unbind();
        }
    }

    fn update_stack(&self) {
        let imp = self.imp();
        let Some(topics) = imp.topics.borrow().clone() else {
            return;
        };

        let page = if topics.n_items() > 0 {
            "topics"
        } else if topics.has_more() || topics.is_loading() {
            "loading"
        } else {
            "empty"
        };
        imp.stack.set_visible_child_name(page);
    }

    /// Loads the next page of topics, if any.
    fn load_more(&self) {
        let Some(topics) = self.imp().topics.borrow().clone() else {
            return;
        };
        if !topics.has_more() || topics.is_loading() {
            return;
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) = topics.load_more().await {
                    log::warn!("Couldn't load the forum topics: {e:?}");
                }
                obj.update_stack();
            }
        ));
    }
}

mod row_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ForumTopicRow {
        pub(super) topic: RefCell<Option<model::ForumTopic>>,
        pub(super) bindings: RefCell<Vec<glib::Binding>>,
        pub(super) handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) icon: OnceCell<super::ForumTopicIcon>,
        pub(super) name_label: gtk::Label,
        pub(super) message_label: gtk::Label,
        pub(super) pinned_icon: gtk::Image,
        pub(super) closed_icon: gtk::Image,
        pub(super) unread_label: gtk::Label,
        pub(super) mention_label: gtk::Label,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicRow {
        const NAME: &'static str = "PaplForumTopicRow";
        type Type = super::ForumTopicRow;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for ForumTopicRow {
        fn constructed(&self) {
            self.parent_constructed();

            let icon = self.icon.get_or_init(|| super::ForumTopicIcon::new(40));

            self.name_label.set_xalign(0.0);
            self.name_label
                .set_ellipsize(gtk::pango::EllipsizeMode::End);
            self.name_label.add_css_class("heading");

            self.message_label.set_xalign(0.0);
            self.message_label
                .set_ellipsize(gtk::pango::EllipsizeMode::End);
            self.message_label.add_css_class("dim-label");

            self.closed_icon.set_icon_name(Some("padlock2-symbolic"));
            self.closed_icon.set_tooltip_text(Some(&gettext("Closed")));
            self.pinned_icon.set_icon_name(Some("view-pin-symbolic"));
            self.pinned_icon.set_tooltip_text(Some(&gettext("Pinned")));
            for icon in [&self.closed_icon, &self.pinned_icon] {
                icon.add_css_class("dim-label");
                icon.set_valign(gtk::Align::Center);
            }

            self.unread_label.add_css_class("unread-count");
            self.unread_label.set_valign(gtk::Align::Center);

            // The topic in which the user was mentioned, as in the chat list.
            self.mention_label.set_label("@");
            self.mention_label.add_css_class("unread-mention-count");
            self.mention_label.set_valign(gtk::Align::Center);
            self.mention_label
                .set_tooltip_text(Some(&gettext("You were mentioned")));

            let title_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            title_box.append(&self.closed_icon);
            title_box.append(&self.name_label);

            let text_box = gtk::Box::new(gtk::Orientation::Vertical, 3);
            text_box.set_hexpand(true);
            text_box.set_valign(gtk::Align::Center);
            text_box.append(&title_box);
            text_box.append(&self.message_label);

            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.set_margin_top(6);
            row.set_margin_bottom(6);
            row.append(icon);
            row.append(&text_box);
            row.append(&self.pinned_icon);
            row.append(&self.mention_label);
            row.append(&self.unread_label);

            self.obj().set_child(Some(&row));
        }
    }

    impl WidgetImpl for ForumTopicRow {}
    impl BinImpl for ForumTopicRow {}
}

glib::wrapper! {
    /// A row of the topic list: the name of the topic, the preview of its
    /// last message and its unread count.
    pub(crate) struct ForumTopicRow(ObjectSubclass<row_imp::ForumTopicRow>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ForumTopicRow {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ForumTopicRow {
    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.borrow().clone()
    }

    pub(crate) fn set_topic(&self, topic: Option<model::ForumTopic>) {
        let imp = self.imp();

        for binding in imp.bindings.take() {
            binding.unbind();
        }
        if let (Some(old), Some(handler)) = (self.topic(), imp.handler.take()) {
            old.disconnect(handler);
        }

        if let Some(topic) = &topic {
            let mut bindings = imp.bindings.borrow_mut();
            bindings.push(
                topic
                    .bind_property("unread-mention-count", &imp.mention_label, "visible")
                    .transform_to(|_, count: i32| Some(count > 0))
                    .sync_create()
                    .build(),
            );
            bindings.push(
                topic
                    .bind_property("name", &imp.name_label, "label")
                    .sync_create()
                    .build(),
            );
            bindings.push(
                topic
                    .bind_property("is-closed", &imp.closed_icon, "visible")
                    .sync_create()
                    .build(),
            );
            bindings.push(
                topic
                    .bind_property("is-pinned", &imp.pinned_icon, "visible")
                    .sync_create()
                    .build(),
            );
            bindings.push(
                topic
                    .bind_property("unread-count", &imp.unread_label, "label")
                    .transform_to(|_, count: i32| Some(count.to_string()))
                    .sync_create()
                    .build(),
            );
            bindings.push(
                topic
                    .bind_property("unread-count", &imp.unread_label, "visible")
                    .transform_to(|_, count: i32| Some(count > 0))
                    .sync_create()
                    .build(),
            );

            let handler = topic.connect_last_message_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.update_message_preview()
            ));
            imp.handler.replace(Some(handler));
        }

        imp.icon.get().unwrap().set_topic(topic.as_ref());
        imp.topic.replace(topic);
        self.update_message_preview();
    }

    fn update_message_preview(&self) {
        let text = self
            .topic()
            .and_then(|topic| topic.last_message())
            .map(|message| {
                let content = strings::message_content(&message);
                if message.is_outgoing() {
                    content
                } else {
                    format!(
                        "{}: {content}",
                        strings::message_sender(&message.sender(), false)
                    )
                }
            })
            .unwrap_or_default();

        let label = &self.imp().message_label;
        label.set_visible(!text.is_empty());
        // The preview is a single line.
        label.set_label(&text.replace('\n', " "));
    }
}

/// The checks of the topic list that need GTK, see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    use crate::model::test_support::*;

    isolated(|| {
        let session = session();
        let chat = add_forum_chat(&session, -100);
        let topics = chat.forum_topics().unwrap();
        // Nothing is left to load, as TDLib doesn't answer in tests.
        topics.set_has_more(false);

        let view: ForumTopicsView = glib::Object::new();
        view.set_chat(Some(&chat));
        assert_eq!(view.imp().window_title.title(), "Forum");
        assert_eq!(view.imp().stack.visible_child_name().unwrap(), "empty");

        let news = topics
            .upsert(forum_topic(-100, 2, "News", 20, false))
            .unwrap();
        assert_eq!(view.imp().stack.visible_child_name().unwrap(), "topics");

        let activated = std::rc::Rc::new(RefCell::new(None));
        view.connect_local(
            "topic-activated",
            false,
            clone!(
                #[strong]
                activated,
                move |values| {
                    activated.replace(values[1].get::<model::ForumTopic>().ok());
                    None
                }
            ),
        );
        view.imp().on_list_view_activated(0);
        assert_eq!(*activated.borrow(), Some(news.clone()));

        let row = ForumTopicRow::default();
        row.set_topic(Some(news.clone()));
        assert_eq!(row.imp().name_label.label(), "News");
        assert!(!row.imp().unread_label.is_visible());
        assert!(!row.imp().mention_label.is_visible());
        let mut td_news = forum_topic(-100, 2, "News", 20, false);
        td_news.unread_mention_count = 1;
        topics.upsert(td_news);
        assert!(row.imp().mention_label.is_visible());
        assert!(!row.imp().message_label.is_visible());

        view.set_chat(None);
        row.set_topic(None);
    });
}
