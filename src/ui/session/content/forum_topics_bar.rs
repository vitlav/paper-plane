//! The topics of a forum, shown beside the messages of the open topic to
//! switch to another one: a column on the left, or a strip at the top.
//! With room enough the topics have their names, otherwise only their icons.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::gio;
use gtk::glib;

use super::forum_topic_icon::ForumTopicIcon;
use crate::model;
use crate::utils;

/// The size of the topic icons.
const ICON_SIZE: i32 = 32;
/// The width of the column with the topic names.
const NAMES_WIDTH: i32 = 220;

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct ForumTopicsBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic: RefCell<Option<model::ForumTopic>>,
        pub(super) topics: RefCell<Option<model::ForumTopicList>>,
        pub(super) topics_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) orientation: Cell<gtk::Orientation>,
        pub(super) show_names: Cell<bool>,
        pub(super) scrolled_window: gtk::ScrolledWindow,
        pub(super) list_view: gtk::ListView,
        pub(super) selection: gtk::SingleSelection,
    }

    impl Default for ForumTopicsBar {
        fn default() -> Self {
            let selection = gtk::SingleSelection::new(None::<gio::ListModel>);
            selection.set_autoselect(false);
            selection.set_can_unselect(true);

            Self {
                chat: Default::default(),
                topic: Default::default(),
                topics: Default::default(),
                topics_handler: Default::default(),
                orientation: Cell::new(gtk::Orientation::Vertical),
                show_names: Cell::new(true),
                scrolled_window: Default::default(),
                list_view: Default::default(),
                selection,
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicsBar {
        const NAME: &'static str = "PaplForumTopicsBar";
        type Type = super::ForumTopicsBar;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("forumtopicsbar");
        }
    }

    impl ObjectImpl for ForumTopicsBar {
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
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<model::ForumTopic>("topic")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecEnum::builder_with_default(
                        "orientation",
                        gtk::Orientation::Vertical,
                    )
                    .explicit_notify()
                    .build(),
                    glib::ParamSpecBoolean::builder("show-names")
                        .default_value(true)
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();
            match pspec.name() {
                "chat" => obj.set_chat(value.get::<Option<model::Chat>>().unwrap().as_ref()),
                "topic" => {
                    obj.set_topic(value.get::<Option<model::ForumTopic>>().unwrap().as_ref())
                }
                "orientation" => obj.set_orientation(value.get().unwrap()),
                "show-names" => obj.set_show_names(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();
            match pspec.name() {
                "chat" => obj.chat().to_value(),
                "topic" => obj.topic().to_value(),
                "orientation" => obj.orientation().to_value(),
                "show-names" => obj.show_names().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(clone!(
                #[weak]
                obj,
                move |_, list_item| {
                    let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                    let chip = ForumTopicChip::default();
                    obj.bind_property("show-names", &chip, "show-names")
                        .sync_create()
                        .build();
                    // In a strip every topic gets the width it needs, so its
                    // name is not shortened.
                    obj.bind_property("orientation", &chip.imp().name_label, "ellipsize")
                        .transform_to(|_, orientation: gtk::Orientation| {
                            Some(if orientation == gtk::Orientation::Vertical {
                                gtk::pango::EllipsizeMode::End
                            } else {
                                gtk::pango::EllipsizeMode::None
                            })
                        })
                        .sync_create()
                        .build();
                    list_item.set_child(Some(&chip));
                }
            ));
            factory.connect_bind(|_, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                let chip = list_item.child().and_downcast::<ForumTopicChip>().unwrap();
                chip.set_topic(list_item.item().and_downcast::<model::ForumTopic>());
            });
            factory.connect_unbind(|_, list_item| {
                let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
                if let Some(chip) = list_item.child().and_downcast::<ForumTopicChip>() {
                    chip.set_topic(None);
                }
            });

            self.list_view.set_factory(Some(&factory));
            self.list_view.set_model(Some(&self.selection));
            self.list_view.set_single_click_activate(true);
            self.list_view.add_css_class("navigation-sidebar");
            self.list_view.connect_activate(clone!(
                #[weak]
                obj,
                move |_, position| obj.activate(position)
            ));

            self.scrolled_window.set_child(Some(&self.list_view));
            self.scrolled_window.connect_edge_reached(clone!(
                #[weak]
                obj,
                move |_, position| {
                    if matches!(
                        position,
                        gtk::PositionType::Bottom | gtk::PositionType::Right
                    ) {
                        obj.load_more();
                    }
                }
            ));
            obj.set_child(Some(&self.scrolled_window));

            obj.update_layout();
        }

        fn dispose(&self) {
            self.obj().disconnect_topics();
        }
    }

    impl WidgetImpl for ForumTopicsBar {}
    impl BinImpl for ForumTopicsBar {}
}

glib::wrapper! {
    pub(crate) struct ForumTopicsBar(ObjectSubclass<imp::ForumTopicsBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ForumTopicsBar {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ForumTopicsBar {
    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }
        let imp = self.imp();

        self.disconnect_topics();

        let topics = chat.and_then(model::Chat::forum_topics);
        imp.selection.set_model(topics.as_ref());
        if let Some(topics) = &topics {
            // A moved topic is removed and inserted again, which loses its
            // selection.
            let handler = topics.connect_items_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _, _, _| obj.sync_selection(false)
            ));
            imp.topics_handler.replace(Some(handler));
        }
        imp.topics.replace(topics);
        imp.chat.set(chat);

        self.sync_selection(true);
        self.load_more();
        self.notify("chat");
    }

    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.borrow().clone()
    }

    /// Sets the topic that is open, which is shown as selected.
    pub(crate) fn set_topic(&self, topic: Option<&model::ForumTopic>) {
        if self.topic().as_ref() == topic {
            return;
        }
        self.imp().topic.replace(topic.cloned());
        self.sync_selection(true);
        self.notify("topic");
    }

    pub(crate) fn orientation(&self) -> gtk::Orientation {
        self.imp().orientation.get()
    }

    pub(crate) fn set_orientation(&self, orientation: gtk::Orientation) {
        if self.orientation() == orientation {
            return;
        }
        self.imp().orientation.set(orientation);
        self.update_layout();
        self.notify("orientation");
    }

    pub(crate) fn show_names(&self) -> bool {
        self.imp().show_names.get()
    }

    pub(crate) fn set_show_names(&self, show_names: bool) {
        if self.show_names() == show_names {
            return;
        }
        self.imp().show_names.set(show_names);
        self.update_layout();
        self.notify("show-names");
    }

    fn update_layout(&self) {
        let imp = self.imp();
        let vertical = self.orientation() == gtk::Orientation::Vertical;

        imp.list_view.set_orientation(self.orientation());
        if vertical {
            imp.scrolled_window
                .set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
            self.set_width_request(if self.show_names() { NAMES_WIDTH } else { -1 });
            self.add_css_class("vertical");
            self.remove_css_class("horizontal");
        } else {
            imp.scrolled_window
                .set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
            self.set_width_request(-1);
            self.add_css_class("horizontal");
            self.remove_css_class("vertical");
        }
        imp.scrolled_window.set_propagate_natural_height(!vertical);
    }

    /// Selects the open topic, and shows it if `scroll` is set.
    fn sync_selection(&self, scroll: bool) {
        let imp = self.imp();
        let position = self.topic().and_then(|topic| {
            let topics = imp.topics.borrow();
            let topics = topics.as_ref()?;
            (0..topics.n_items()).find(|i| topics.item(*i).as_ref() == Some(topic.upcast_ref()))
        });

        match position {
            Some(position) => {
                if imp.selection.selected() != position {
                    imp.selection.set_selected(position);
                }
                if scroll {
                    imp.list_view
                        .scroll_to(position, gtk::ListScrollFlags::NONE, None);
                }
            }
            None => imp.selection.set_selected(gtk::INVALID_LIST_POSITION),
        }
    }

    fn activate(&self, position: u32) {
        let topic = self
            .imp()
            .selection
            .item(position)
            .and_downcast::<model::ForumTopic>();
        match topic {
            Some(topic) => self.emit_by_name::<()>("topic-activated", &[&topic]),
            None => self.sync_selection(false),
        }
    }

    pub(crate) fn connect_topic_activated<F: Fn(&Self, &model::ForumTopic) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("topic-activated", false, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let topic = values[1].get::<model::ForumTopic>().unwrap();
            f(&obj, &topic);
            None
        })
    }

    /// Loads the next page of topics, if any.
    fn load_more(&self) {
        let Some(topics) = self.imp().topics.borrow().clone() else {
            return;
        };
        if !topics.has_more() || topics.is_loading() {
            return;
        }

        utils::spawn(async move {
            if let Err(e) = topics.load_more().await {
                log::warn!("Couldn't load the forum topics: {e:?}");
            }
        });
    }

    fn disconnect_topics(&self) {
        let imp = self.imp();
        if let (Some(topics), Some(handler)) =
            (imp.topics.borrow().as_ref(), imp.topics_handler.take())
        {
            topics.disconnect(handler);
        }
    }
}

mod chip_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ForumTopicChip {
        pub(super) topic: RefCell<Option<model::ForumTopic>>,
        pub(super) bindings: RefCell<Vec<glib::Binding>>,
        pub(super) unread_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) show_names: Cell<bool>,
        pub(super) icon: OnceCell<ForumTopicIcon>,
        pub(super) badge: gtk::Label,
        pub(super) name_label: gtk::Label,
        pub(super) unread_label: gtk::Label,
        pub(super) mention_label: gtk::Label,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicChip {
        const NAME: &'static str = "PaplForumTopicChip";
        type Type = super::ForumTopicChip;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for ForumTopicChip {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecBoolean::builder("show-names")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "show-names" => self.obj().set_show_names(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "show-names" => self.show_names.get().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let topic_icon = self.icon.get_or_init(|| ForumTopicIcon::new(ICON_SIZE));

            // Without the names, the unread count is a badge on the icon.
            self.badge.add_css_class("unread-count");
            self.badge.add_css_class("topic-badge");
            self.badge.set_halign(gtk::Align::End);
            self.badge.set_valign(gtk::Align::Start);
            self.badge.set_can_target(false);

            let icon = gtk::Overlay::new();
            icon.set_child(Some(topic_icon));
            icon.add_overlay(&self.badge);
            icon.set_valign(gtk::Align::Center);
            icon.set_halign(gtk::Align::Center);

            self.name_label.set_xalign(0.0);
            self.name_label.set_hexpand(true);
            self.name_label
                .set_ellipsize(gtk::pango::EllipsizeMode::End);
            self.name_label.set_max_width_chars(20);

            self.unread_label.add_css_class("unread-count");
            self.unread_label.set_valign(gtk::Align::Center);

            self.mention_label.set_label("@");
            self.mention_label.add_css_class("unread-mention-count");
            self.mention_label.set_valign(gtk::Align::Center);
            self.mention_label
                .set_tooltip_text(Some(&gettext("You were mentioned")));

            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.append(&icon);
            row.append(&self.name_label);
            row.append(&self.mention_label);
            row.append(&self.unread_label);

            self.obj().set_child(Some(&row));
            self.obj().update_visibility();
        }
    }

    impl WidgetImpl for ForumTopicChip {}
    impl BinImpl for ForumTopicChip {}
}

glib::wrapper! {
    /// A topic of the bar: its icon, and its name if there is room for it.
    pub(crate) struct ForumTopicChip(ObjectSubclass<chip_imp::ForumTopicChip>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ForumTopicChip {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ForumTopicChip {
    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.borrow().clone()
    }

    pub(crate) fn set_show_names(&self, show_names: bool) {
        if self.imp().show_names.get() == show_names {
            return;
        }
        self.imp().show_names.set(show_names);
        self.update_visibility();
        self.notify("show-names");
    }

    pub(crate) fn set_topic(&self, topic: Option<model::ForumTopic>) {
        let imp = self.imp();
        for binding in imp.bindings.take() {
            binding.unbind();
        }
        if let Some(old) = self.topic() {
            for handler in imp.unread_handlers.take() {
                old.disconnect(handler);
            }
        }

        if let Some(topic) = &topic {
            let mut bindings = imp.bindings.borrow_mut();
            for (source, target, property) in [
                ("name", imp.name_label.upcast_ref::<glib::Object>(), "label"),
                ("name", self.upcast_ref(), "tooltip-text"),
            ] {
                bindings.push(
                    topic
                        .bind_property(source, target, property)
                        .sync_create()
                        .build(),
                );
            }
            bindings.push(
                topic
                    .bind_property("unread-count", &imp.unread_label, "label")
                    .transform_to(|_, count: i32| Some(count.to_string()))
                    .sync_create()
                    .build(),
            );
            let update = clone!(
                #[weak(rename_to = obj)]
                self,
                move |_: &model::ForumTopic| obj.update_visibility()
            );
            imp.unread_handlers.replace(vec![
                topic.connect_unread_count_notify(update.clone()),
                topic.connect_unread_mention_count_notify(update),
            ]);
        }

        imp.icon.get().unwrap().set_topic(topic.as_ref());
        imp.topic.replace(topic);
        self.update_visibility();
    }

    fn update_visibility(&self) {
        let imp = self.imp();
        let show_names = imp.show_names.get();
        let topic = self.topic();
        let unread = topic.as_ref().map_or(0, model::ForumTopic::unread_count);
        let has_mention = topic
            .as_ref()
            .is_some_and(|topic| topic.unread_mention_count() > 0);

        imp.name_label.set_visible(show_names);
        imp.unread_label.set_visible(show_names && unread > 0);
        imp.mention_label.set_visible(show_names && has_mention);

        // Without the names there is one badge: a mention matters more than
        // the number of unread messages.
        if has_mention {
            imp.badge.set_label("@");
            imp.badge.remove_css_class("unread-count");
            imp.badge.add_css_class("unread-mention-count");
        } else {
            imp.badge.set_label(&unread.to_string());
            imp.badge.remove_css_class("unread-mention-count");
            imp.badge.add_css_class("unread-count");
        }
        imp.badge
            .set_visible(!show_names && (has_mention || unread > 0));
    }
}

/// The checks of the topic bar that need GTK, see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    use crate::model::test_support::*;

    isolated(|| {
        let session = session();
        let chat = add_forum_chat(&session, -100);
        let topics = chat.forum_topics().unwrap();
        topics.set_has_more(false);
        let news = topics
            .upsert(forum_topic(-100, 2, "News", 20, false))
            .unwrap();
        let chat_topic = topics
            .upsert(forum_topic(-100, 3, "Chat", 10, false))
            .unwrap();

        let bar = ForumTopicsBar::default();
        bar.set_chat(Some(&chat));
        bar.set_topic(Some(&chat_topic));
        assert_eq!(bar.imp().selection.selected(), 1);

        // A topic that moves stays selected.
        topics.upsert(forum_topic(-100, 3, "Chat", 30, false));
        assert_eq!(bar.imp().selection.selected(), 0);

        let activated = std::rc::Rc::new(RefCell::new(None));
        bar.connect_topic_activated(clone!(
            #[strong]
            activated,
            move |_, topic| {
                activated.replace(Some(topic.clone()));
            }
        ));
        bar.activate(1);
        assert_eq!(*activated.borrow(), Some(news.clone()));

        bar.set_orientation(gtk::Orientation::Horizontal);
        bar.set_show_names(false);
        let chip = ForumTopicChip::default();
        chip.set_show_names(false);
        chip.set_topic(Some(news.clone()));
        assert!(!chip.imp().name_label.is_visible());
        assert!(!chip.imp().badge.is_visible());
        let mut td_news = forum_topic(-100, 2, "News", 20, false);
        td_news.unread_count = 3;
        topics.upsert(td_news.clone());
        assert!(chip.imp().badge.is_visible());
        assert_eq!(chip.imp().badge.label(), "3");
        td_news.unread_mention_count = 1;
        topics.upsert(td_news);
        assert_eq!(chip.imp().badge.label(), "@");
        assert!(chip.imp().badge.has_css_class("unread-mention-count"));
        chip.set_show_names(true);
        assert!(!chip.imp().badge.is_visible());
        assert!(chip.imp().mention_label.is_visible());
        assert!(chip.imp().unread_label.is_visible());
        assert!(chip.imp().name_label.is_visible());
        assert_eq!(chip.tooltip_text().unwrap(), "News");

        bar.set_chat(None);
        chip.set_topic(None);
    });
}
