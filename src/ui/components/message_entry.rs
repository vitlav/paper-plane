use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use glib::subclass::Signal;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/components/message_entry.ui")]
    pub(crate) struct MessageEntry {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) formatted_text: RefCell<Option<model::BoxedFormattedText>>,
        #[template_child]
        pub(super) overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) placeholder: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) emoji_button: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) click_gesture: TemplateChild<gtk::GestureClick>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) text_view: TemplateChild<gtk::TextView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageEntry {
        const NAME: &'static str = "PaplMessageEntry";
        type Type = super::MessageEntry;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageEntry {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("activate").build(),
                    Signal::builder("paste-clipboard").build(),
                    Signal::builder("emoji-button-press")
                        .param_types([gtk::Image::static_type()])
                        .build(),
                ]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecBoxed::builder::<model::BoxedFormattedText>("formatted-text")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecString::builder("placeholder-text")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "formatted-text" => obj.set_formatted_text(value.get().unwrap()),
                "placeholder-text" => obj.set_placeholder_text(value.get().unwrap()),
                "chat" => obj.set_chat(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "formatted-text" => obj.formatted_text().to_value(),
                "placeholder-text" => obj.placeholder_text().to_value(),
                "chat" => obj.chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            self.placeholder.connect_text_notify(clone!(
                #[weak]
                obj,
                move |_| obj.notify("placeholder-text")
            ));

            // Handle the enter key to emit the "activate" signal if neither the "ctrl" nor the
            // "shift" modifier are pressed at the same time.
            let key_events = gtk::EventControllerKey::new();
            key_events.connect_key_pressed(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, key, _, modifier| {
                    if !modifier.contains(gdk::ModifierType::CONTROL_MASK)
                        && !modifier.contains(gdk::ModifierType::SHIFT_MASK)
                        && (key == gdk::Key::Return || key == gdk::Key::KP_Enter)
                    {
                        obj.emit_by_name::<()>("activate", &[]);
                        glib::Propagation::Stop
                    } else {
                        glib::Propagation::Proceed
                    }
                }
            ));
            self.text_view.add_controller(key_events);

            let press = gtk::GestureClick::new();
            press.connect_pressed(clone!(
                #[weak]
                obj,
                move |_, _, _, _| {
                    obj.emit_by_name::<()>("emoji-button-press", &[&*obj.imp().emoji_button]);
                }
            ));
            self.emoji_button.add_controller(press);

            // A long press, on a touchscreen, opens the menu of the text
            // (paste, emoji...) where it was pressed, as a right click does.
            let long_press = gtk::GestureLongPress::builder().touch_only(true).build();
            long_press.connect_pressed(clone!(
                #[weak]
                obj,
                move |gesture, x, y| {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    obj.show_menu_at(x, y);
                }
            ));
            // The click gesture claims the presses, which would deny a gesture
            // of its own: in one group, they share the claim.
            self.text_view.add_controller(long_press.clone());
            long_press.group_with(&*self.click_gesture);

            self.text_view.buffer().connect_changed(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.text_buffer_changed();
                    obj.resync_scroll();
                }
            ));

            self.text_view.connect_paste_clipboard(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.emit_by_name::<()>("paste-clipboard", &[]);
                }
            ));
        }

        fn dispose(&self) {
            self.overlay.unparent();
        }
    }

    impl WidgetImpl for MessageEntry {
        fn grab_focus(&self) -> bool {
            self.text_view.grab_focus()
        }
    }

    #[gtk::template_callbacks]
    impl MessageEntry {
        #[template_callback]
        fn on_gesture_click_pressed(gesture_click: &gtk::GestureClick) {
            gesture_click.set_state(gtk::EventSequenceState::Claimed);
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageEntry(ObjectSubclass<imp::MessageEntry>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageEntry {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn text_buffer_changed(&self) {
        let imp = self.imp();
        let buffer = imp.text_view.buffer();
        let text: String = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .into();

        if text.is_empty() {
            imp.formatted_text.replace(None);
            imp.placeholder.set_visible(true);
        } else {
            let formatted_text = tdlib::types::FormattedText {
                text,
                entities: vec![],
            };
            imp.formatted_text
                .replace(Some(model::BoxedFormattedText(formatted_text)));

            imp.placeholder.set_visible(false);
        }

        self.notify("formatted-text");
    }

    /// Keeps the scroll of the text in step with the height of the field.
    ///
    /// A new line scrolls the text to the cursor, with an animation, before
    /// the field grows to show the line; GTK does not update the scroll range
    /// of a text view resized during such an animation, so the text kept the
    /// scroll and hid under the top edge above an empty strip. For a few
    /// frames, a stale range is updated by allocating the text view again.
    fn resync_scroll(&self) {
        let imp = self.imp();
        let frames = std::cell::Cell::new(0);
        imp.text_view.add_tick_callback(move |text_view, _| {
            frames.set(frames.get() + 1);
            let page = text_view.vadjustment().map_or(0.0, |adj| adj.page_size());
            if is_scroll_range_stale(page, text_view.height()) {
                text_view.queue_allocate();
            }
            if frames.get() < RESYNC_FRAMES {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    /// Insert text inside the message entry at the cursor position,
    /// deleting eventual selected text
    pub(crate) fn insert_at_cursor(&self, text: &str) {
        let buffer = self.imp().text_view.buffer();
        buffer.begin_user_action();
        buffer.delete_selection(true, true);
        buffer.insert_at_cursor(text);
        buffer.end_user_action();
    }

    /// Opens the menu of the text (paste, emoji...) with the cursor at the
    /// point `x`, `y` of the text view.
    fn show_menu_at(&self, x: f64, y: f64) {
        let text_view = &*self.imp().text_view;
        text_view.grab_focus();
        let (bx, by) =
            text_view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        if let Some(iter) = text_view.iter_at_location(bx, by) {
            // A press in the selection keeps it, to copy or cut it.
            let buffer = text_view.buffer();
            let in_selection = buffer
                .selection_bounds()
                .is_some_and(|(start, end)| iter.in_range(&start, &end));
            if !in_selection {
                buffer.place_cursor(&iter);
            }
        }
        if let Err(e) = text_view.activate_action("menu.popup", None) {
            log::warn!("Failed to open the menu of the composer: {e}");
        }
    }

    /// Types `text` at the cursor as the keyboard does, for the automation.
    pub(crate) fn auto_type(&self, text: &str) {
        let text_view = &*self.imp().text_view;
        text_view.grab_focus();
        text_view.emit_insert_at_cursor(text);
        // The keyboard scrolls the text to the cursor, see
        // gtk_text_view_commit_text.
        text_view.scroll_mark_onscreen(&text_view.buffer().get_insert());
    }

    /// The long press of `show_menu_at` in the middle of the text, for the
    /// automation.
    pub(crate) fn long_press_at_middle(&self) {
        let text_view = &*self.imp().text_view;
        self.show_menu_at(
            text_view.width() as f64 / 2.0,
            text_view.height() as f64 / 2.0,
        );
    }

    /// The state of the composer for the automation: whether it has the
    /// focus, the heights of the field and of the text, the scroll position,
    /// the scroll range and page, where the cursor is shown, and the items of the open menu.
    pub(crate) fn auto_state(&self) -> String {
        let imp = self.imp();
        let text_view = &*imp.text_view;
        let adj = imp.scrolled_window.vadjustment();
        let buffer = text_view.buffer();
        let cursor = text_view.iter_location(&buffer.iter_at_mark(&buffer.get_insert()));
        let (_, cursor_y) =
            text_view.buffer_to_window_coords(gtk::TextWindowType::Widget, 0, cursor.y());
        // The cursor, in the coordinates of the visible part of the text.
        let cursor_top = cursor_y as f64;
        let menu = std::iter::successors(text_view.first_child(), |w| w.next_sibling())
            .filter_map(|w| w.downcast::<gtk::PopoverMenu>().ok())
            .find(|menu| menu.is_visible())
            .and_then(|menu| menu.menu_model())
            .map(|model| menu_labels(&model).join(","))
            .unwrap_or_default();
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            text_view.has_focus(),
            self.height(),
            imp.scrolled_window.height(),
            text_view.height(),
            adj.value(),
            adj.upper(),
            adj.page_size(),
            cursor_top,
            cursor.height(),
            menu,
        )
    }

    pub(crate) fn formatted_text(&self) -> Option<model::BoxedFormattedText> {
        self.imp().formatted_text.borrow().clone()
    }

    pub(crate) fn set_formatted_text(&self, formatted_text: Option<model::BoxedFormattedText>) {
        if self.formatted_text() == formatted_text {
            return;
        }

        let text = formatted_text.map(|f| f.0.text).unwrap_or_default();
        self.imp().text_view.buffer().set_text(&text);
    }

    pub(crate) async fn as_markdown(&self) -> Option<tdlib::types::FormattedText> {
        let text = self.imp().formatted_text.borrow().clone().map(|f| f.0)?;
        let client_id = self.chat().unwrap().session_().client_().id();

        tdlib::functions::parse_markdown(text.clone(), client_id)
            .await
            .map(|text| {
                let tdlib::enums::FormattedText::FormattedText(text) = text;
                text
            })
            .ok()
            .or(Some(text))
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<model::Chat>) {
        if self.chat() == chat {
            return;
        }

        self.imp().chat.set(chat.as_ref());
        self.notify("chat");
    }

    pub(crate) fn connect_formatted_text_notify<F: Fn(&Self, &glib::ParamSpec) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_notify_local(Some("formatted-text"), f)
    }

    pub(crate) fn placeholder_text(&self) -> Option<glib::GString> {
        self.imp().placeholder.text()
    }

    pub(crate) fn set_placeholder_text(&self, placeholder_text: Option<&str>) {
        self.imp().placeholder.set_text(placeholder_text);
    }

    pub(crate) fn connect_activate<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("activate", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);

            None
        })
    }

    pub(crate) fn connect_paste_clipboard<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("paste-clipboard", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj);

            None
        })
    }

    pub(crate) fn connect_emoji_button_press<F: Fn(&Self, gtk::Image) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("emoji-button-press", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let button = values[1].get::<gtk::Image>().unwrap();
            f(&obj, button);

            None
        })
    }
}

/// How many frames after a change of the text the scroll range is checked:
/// longer than the scroll animation of GTK.
const RESYNC_FRAMES: u32 = 30;

/// Whether the scroll range of a text view of height `height`, whose visible
/// part is `page` high, is stale: the text view has no borders, so they are
/// equal once it is up to date.
fn is_scroll_range_stale(page: f64, height: i32) -> bool {
    (page - height as f64).abs() >= 1.0
}

/// The labels of the items of `model` and of its sections, without the
/// mnemonic underscores.
fn menu_labels(model: &gio::MenuModel) -> Vec<String> {
    let mut labels = Vec::new();
    for i in 0..model.n_items() {
        if let Some(label) = model
            .item_attribute_value(i, gio::MENU_ATTRIBUTE_LABEL, None)
            .and_then(|v| v.get::<String>())
        {
            labels.push(label.replace('_', ""));
        }
        if let Some(section) = model.item_link(i, gio::MENU_LINK_SECTION) {
            labels.extend(menu_labels(&section));
        }
    }
    labels
}

impl Default for MessageEntry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scroll_range_is_stale_unless_it_is_the_height() {
        assert!(is_scroll_range_stale(28.0, 44));
        assert!(!is_scroll_range_stale(44.0, 44));
    }
}
