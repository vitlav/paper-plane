//! The keyboards of bots: the inline keyboard below a message and the reply
//! keyboard that replaces the system keyboard in the composer.
//!
//! Buttons that leave the application (links, logins on websites) ask the
//! user first, as Telegram does: the text of a button doesn't show where it
//! leads. Mini Apps open in a [`super::mini_app::MiniApp`]. The buttons that
//! share data of the user (phone number, location, chats) are not supported
//! yet and say so.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// The spacing between the buttons, and between the rows.
const SPACING: i32 = 4;
/// The width of the widest message bubble, see `MessageBubble`.
const MAX_WIDTH: i32 = 510;

/// The text an inline button of type "switch inline" puts into the composer:
/// the mention of the bot, then the query.
pub(crate) fn inline_query_text(bot_username: &str, query: &str) -> String {
    format!("@{bot_username} {query}")
}

/// The CSS class of a button style, if it has one.
fn style_class(style: &tdlib::enums::ButtonStyle) -> Option<&'static str> {
    use tdlib::enums::ButtonStyle::*;
    match style {
        Default => None,
        Primary => Some("suggested-action"),
        Danger => Some("destructive-action"),
        Success => Some("success"),
        // TDLib 1.8.71: a callback button drawn as a link.
        Link => Some("flat"),
    }
}

/// A button of a keyboard. The label is ellipsized, so that a keyboard is
/// never wider than the message it belongs to.
fn keyboard_button(text: &str, style: &tdlib::enums::ButtonStyle) -> gtk::Button {
    let label = gtk::Label::builder()
        .label(text)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let button = gtk::Button::builder()
        .child(&label)
        .tooltip_text(text)
        .hexpand(true)
        .build();
    if let Some(class) = style_class(style) {
        button.add_css_class(class);
    }
    button
}

fn window_of(widget: &impl IsA<gtk::Widget>) -> Option<gtk::Window> {
    widget.root().and_downcast::<gtk::Window>()
}

fn launch_uri(widget: &impl IsA<gtk::Widget>, uri: &str) {
    #[cfg(not(feature = "mini-apps"))]
    if is_mini_app_link(uri) {
        show_mini_apps_unavailable(widget);
        return;
    }
    gtk::UriLauncher::new(uri).launch(
        window_of(widget).as_ref(),
        gio::Cancellable::NONE,
        |result| {
            if let Err(e) = result {
                log::warn!("Error opening a link of a bot: {e:?}");
            }
        },
    );
}

#[cfg(not(feature = "mini-apps"))]
fn is_mini_app_link(uri: &str) -> bool {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.strip_prefix("www.").unwrap_or(authority);
    if !matches!(
        (scheme, host),
        ("https", "t.me" | "telegram.me") | ("http", "t.me" | "telegram.me")
    ) {
        return false;
    }
    let query = rest
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or_default();
    query.split(['&', '#']).any(|parameter| {
        matches!(
            parameter.split('=').next(),
            Some("startapp" | "startattach")
        )
    })
}

/// Opens `url` after the user confirmed it.
pub(crate) async fn confirm_and_open_url(widget: &impl IsA<gtk::Widget>, url: &str) {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Open Link?"))
        .body(url)
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("open", &gettext("_Open"))]);
    dialog.set_default_response(Some("open"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);

    if dialog.choose_future(Some(widget)).await == "open" {
        launch_uri(widget, url);
    }
}

pub(crate) fn show_unsupported(widget: &impl IsA<gtk::Widget>) {
    utils::show_toast(widget, gettext("This button is not supported yet"));
}

#[cfg(not(feature = "mini-apps"))]
pub(crate) fn show_mini_apps_unavailable(widget: &impl IsA<gtk::Widget>) {
    utils::show_toast(widget, gettext("Mini Apps are not available in this build"));
}

/// Shows the answer of a bot to a callback query: an alert or a toast.
async fn show_callback_answer(
    widget: &impl IsA<gtk::Widget>,
    answer: tdlib::types::CallbackQueryAnswer,
) {
    if !answer.text.is_empty() {
        if answer.show_alert {
            let dialog = adw::AlertDialog::builder().body(&answer.text).build();
            dialog.add_responses(&[("ok", &gettext("_OK"))]);
            dialog.choose_future(Some(widget)).await;
        } else {
            utils::show_toast(widget, answer.text);
        }
    }
    if !answer.url.is_empty() {
        confirm_and_open_url(widget, &answer.url).await;
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct InlineKeyboard {
        pub(super) message: RefCell<Option<model::Message>>,
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for InlineKeyboard {
        const NAME: &'static str = "PaplInlineKeyboard";
        type Type = super::InlineKeyboard;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("inlinekeyboard");
        }
    }

    impl ObjectImpl for InlineKeyboard {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_orientation(gtk::Orientation::Vertical);
            obj.set_spacing(SPACING);
            obj.set_visible(false);
        }

        fn dispose(&self) {
            self.obj().set_message(None);
        }
    }

    impl WidgetImpl for InlineKeyboard {
        /// No wider than a message bubble: long labels are ellipsized
        /// instead of widening the message.
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (minimum, natural, minimum_baseline, natural_baseline) =
                self.parent_measure(orientation, for_size);
            if orientation == gtk::Orientation::Horizontal {
                (
                    minimum.min(MAX_WIDTH),
                    natural.min(MAX_WIDTH),
                    minimum_baseline,
                    natural_baseline,
                )
            } else {
                (minimum, natural, minimum_baseline, natural_baseline)
            }
        }
    }
    impl BoxImpl for InlineKeyboard {}
}

glib::wrapper! {
    /// The inline keyboard of a message, shown below it.
    pub(crate) struct InlineKeyboard(ObjectSubclass<imp::InlineKeyboard>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl Default for InlineKeyboard {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl InlineKeyboard {
    /// Shows the inline keyboard of `message`, and follows its changes. The
    /// widget is hidden when the message has none.
    pub(crate) fn set_message(&self, message: Option<&model::Message>) {
        let imp = self.imp();
        if imp.message.borrow().as_ref() == message {
            self.rebuild();
            return;
        }

        if let Some(old) = imp.message.take() {
            if let Some(handler_id) = imp.handler_id.take() {
                old.disconnect(handler_id);
            }
        }

        if let Some(message) = message {
            let handler_id = message.connect_reply_markup_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.rebuild()
            ));
            imp.handler_id.replace(Some(handler_id));
        }
        imp.message.replace(message.cloned());

        self.rebuild();
    }

    fn rebuild(&self) {
        while let Some(child) = self.first_child() {
            self.remove(&child);
        }

        let rows = self
            .imp()
            .message
            .borrow()
            .as_ref()
            .and_then(model::Message::inline_keyboard)
            .unwrap_or_default();
        self.set_visible(!rows.is_empty());

        for row in rows {
            let row_box = gtk::Box::builder()
                .spacing(SPACING)
                .homogeneous(true)
                .build();
            for button in row {
                let widget = keyboard_button(&button.text, &button.style);
                if let tdlib::enums::InlineKeyboardButtonType::Url(data) = &button.r#type {
                    widget.set_tooltip_text(Some(&data.url));
                }
                widget.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |widget| {
                        let kind = button.r#type.clone();
                        utils::spawn(clone!(
                            #[weak]
                            obj,
                            #[weak]
                            widget,
                            async move {
                                obj.activate(&widget, kind).await;
                            }
                        ));
                    }
                ));
                row_box.append(&widget);
            }
            self.append(&row_box);
        }
    }

    async fn activate(&self, button: &gtk::Button, kind: tdlib::enums::InlineKeyboardButtonType) {
        use tdlib::enums::InlineKeyboardButtonType::*;

        let Some(message) = self.imp().message.borrow().clone() else {
            return;
        };

        match kind {
            Url(data) => confirm_and_open_url(self, &data.url).await,
            LoginUrl(data) => self.log_in(&message, data).await,
            Callback(data) => {
                let payload = tdlib::enums::CallbackQueryPayload::Data(
                    tdlib::types::CallbackQueryPayloadData { data: data.data },
                );
                self.send_callback_query(button, &message, payload).await;
            }
            CallbackGame => {
                let tdlib::enums::MessageContent::MessageGame(game) = message.content().0 else {
                    show_unsupported(self);
                    return;
                };
                let payload = tdlib::enums::CallbackQueryPayload::Game(
                    tdlib::types::CallbackQueryPayloadGame {
                        game_short_name: game.game.short_name,
                    },
                );
                self.send_callback_query(button, &message, payload).await;
            }
            SwitchInline(data) => match (&data.target_chat, message.bot_user()) {
                (tdlib::enums::TargetChat::Current, Some(bot)) if !bot.username().is_empty() => {
                    let text = inline_query_text(&bot.username(), &data.query);
                    self.activate_action("chat-history.insert-text", Some(&text.to_variant()))
                        .unwrap();
                }
                _ => show_unsupported(self),
            },
            User(data) => {
                utils::ancestor::<_, ui::Session>(self).select_chat(data.user_id);
            }
            CopyText(data) => {
                self.clipboard().set_text(&data.text);
                utils::show_toast(self, gettext("Copied to clipboard"));
            }
            #[cfg(feature = "mini-apps")]
            WebApp(data) => match message.bot_user() {
                Some(bot) => {
                    let launch = super::mini_app::Launch::Chat(message.chat_());
                    super::mini_app::open(self, &bot, &data.url, launch).await;
                }
                None => show_unsupported(self),
            },
            #[cfg(not(feature = "mini-apps"))]
            WebApp(_) => show_mini_apps_unavailable(self),
            CallbackWithPassword(_) | Buy => show_unsupported(self),
            // TDLib 1.8.71: a button that does nothing.
            Disabled => {}
        }
    }

    async fn send_callback_query(
        &self,
        button: &gtk::Button,
        message: &model::Message,
        payload: tdlib::enums::CallbackQueryPayload,
    ) {
        // The bot may take a while to answer: don't let the button be
        // pressed again meanwhile.
        button.set_sensitive(false);
        let result = message.answer_callback_query(payload).await;
        button.set_sensitive(true);

        match result {
            Ok(answer) => show_callback_answer(self, answer).await,
            // TDLib reports a bot that didn't answer in time with 502; the
            // official apps say nothing then either.
            Err(e) => log::warn!("Error sending a callback query: {e:?}"),
        }
    }

    /// A login button: logs the user in to the website of the bot, if the
    /// user agrees, or opens the website without logging in.
    async fn log_in(
        &self,
        message: &model::Message,
        data: tdlib::types::InlineKeyboardButtonTypeLoginUrl,
    ) {
        let info = match message.login_url_info(data.id).await {
            Ok(info) => info,
            Err(e) => {
                log::warn!("Error getting the login URL of a button: {e:?}");
                confirm_and_open_url(self, &data.url).await;
                return;
            }
        };

        match info {
            tdlib::enums::LoginUrlInfo::Open(open) => {
                if open.skip_confirmation {
                    launch_uri(self, &open.url);
                } else {
                    confirm_and_open_url(self, &open.url).await;
                }
            }
            tdlib::enums::LoginUrlInfo::RequestConfirmation(request) => {
                let dialog = adw::AlertDialog::builder()
                    .heading(gettext_f(
                        "Log In to {domain}?",
                        &[("domain", &request.domain)],
                    ))
                    .body(gettext(
                        "The website will receive your name, username and profile photo.",
                    ))
                    .build();
                let write_access =
                    gtk::CheckButton::with_label(&gettext("Allow the bot to send me messages"));
                if request.request_write_access {
                    dialog.set_extra_child(Some(&write_access));
                }
                dialog.add_responses(&[
                    ("cancel", &gettext("_Cancel")),
                    ("open", &gettext("Open _Without Logging In")),
                    ("log-in", &gettext("_Log In")),
                ]);
                dialog.set_default_response(Some("log-in"));
                dialog.set_close_response("cancel");
                dialog.set_response_appearance("log-in", adw::ResponseAppearance::Suggested);

                match dialog.choose_future(Some(self)).await.as_str() {
                    "open" => launch_uri(self, &request.url),
                    "log-in" => match message.login_url(data.id, write_access.is_active()).await {
                        Ok(url) => launch_uri(self, &url),
                        Err(e) => {
                            log::warn!("Error logging in with a button: {e:?}");
                            utils::show_toast(
                                self,
                                gettext_f("Failed to log in: {error}", &[("error", &e.message)]),
                            );
                        }
                    },
                    _ => {}
                }
            }
        }
    }
}

/// What a reply keyboard does with a pressed button.
type ButtonHandler = Rc<dyn Fn(tdlib::types::KeyboardButton)>;

mod reply_imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct ReplyKeyboard {
        pub(super) on_activated: RefCell<Option<ButtonHandler>>,
    }

    impl std::fmt::Debug for ReplyKeyboard {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("ReplyKeyboard").finish_non_exhaustive()
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ReplyKeyboard {
        const NAME: &'static str = "PaplReplyKeyboard";
        type Type = super::ReplyKeyboard;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("replykeyboard");
        }
    }

    impl ObjectImpl for ReplyKeyboard {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_orientation(gtk::Orientation::Vertical);
            obj.set_spacing(SPACING);
        }
    }

    impl WidgetImpl for ReplyKeyboard {}
    impl BoxImpl for ReplyKeyboard {}
}

glib::wrapper! {
    /// The reply keyboard of a bot, shown in the composer.
    pub(crate) struct ReplyKeyboard(ObjectSubclass<reply_imp::ReplyKeyboard>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl Default for ReplyKeyboard {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ReplyKeyboard {
    /// Calls `f` with the button the user pressed.
    pub(crate) fn connect_activated(&self, f: impl Fn(tdlib::types::KeyboardButton) + 'static) {
        self.imp().on_activated.replace(Some(Rc::new(f)));
    }

    /// Shows the buttons of `rows`.
    pub(crate) fn set_rows(&self, rows: Vec<Vec<tdlib::types::KeyboardButton>>) {
        while let Some(child) = self.first_child() {
            self.remove(&child);
        }

        for row in rows {
            let row_box = gtk::Box::builder()
                .spacing(SPACING)
                .homogeneous(true)
                .build();
            for button in row {
                let widget = keyboard_button(&button.text, &button.style);
                widget.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| {
                        // Not borrowed while it runs: it may change the keyboard.
                        let f = obj.imp().on_activated.borrow().clone();
                        if let Some(f) = f {
                            f(button.clone());
                        }
                    }
                ));
                row_box.append(&widget);
            }
            self.append(&row_box);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_queries_mention_the_bot() {
        assert_eq!(inline_query_text("gif", "cats"), "@gif cats");
        assert_eq!(inline_query_text("gif", ""), "@gif ");
    }

    #[test]
    fn button_styles() {
        use tdlib::enums::ButtonStyle::*;
        assert_eq!(style_class(&Default), None);
        assert_eq!(style_class(&Primary), Some("suggested-action"));
        assert_eq!(style_class(&Danger), Some("destructive-action"));
        assert_eq!(style_class(&Success), Some("success"));
        assert_eq!(style_class(&Link), Some("flat"));
    }

    #[cfg(not(feature = "mini-apps"))]
    #[test]
    fn mini_app_links_need_the_feature() {
        assert!(is_mini_app_link("https://t.me/example?startapp=game"));
        assert!(is_mini_app_link(
            "https://www.telegram.me/example?startattach=data"
        ));
        assert!(!is_mini_app_link("https://t.me/example?start=chat"));
        assert!(!is_mini_app_link("https://example.com/?startapp=game"));
        assert!(!is_mini_app_link(
            "https://t.me/example?start=chat&other=startapp"
        ));
    }
}

/// Checks of the bot keyboards that need GTK, see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    use tdlib::enums::InlineKeyboardButtonType as Kind;

    use crate::model::test_support::*;

    eprintln!("inline keyboards of bot messages");

    let inline_button = |text: &str, r#type: Kind| tdlib::types::InlineKeyboardButton {
        text: text.to_owned(),
        icon_custom_emoji_id: 0,
        style: tdlib::enums::ButtonStyle::Default,
        r#type,
    };
    let markup = || {
        tdlib::enums::ReplyMarkup::InlineKeyboard(tdlib::types::ReplyMarkupInlineKeyboard {
            force_reply: false,
            rows: vec![
                vec![
                    inline_button(
                        "Callback",
                        Kind::Callback(tdlib::types::InlineKeyboardButtonTypeCallback {
                            data: "137".to_owned(),
                        }),
                    ),
                    inline_button(
                        "Link",
                        Kind::Url(tdlib::types::InlineKeyboardButtonTypeUrl {
                            url: "https://example.com/137".to_owned(),
                        }),
                    ),
                ],
                vec![inline_button(
                    "Copy",
                    Kind::CopyText(tdlib::types::InlineKeyboardButtonTypeCopyText {
                        text: "copied 137".to_owned(),
                    }),
                )],
            ],
        })
    };
    let buttons = |keyboard: &InlineKeyboard| -> Vec<Vec<gtk::Button>> {
        keyboard
            .observe_children()
            .snapshot()
            .into_iter()
            .map(|row| {
                row.downcast::<gtk::Widget>()
                    .unwrap()
                    .observe_children()
                    .snapshot()
                    .into_iter()
                    .filter_map(|b| b.downcast::<gtk::Button>().ok())
                    .collect()
            })
            .collect()
    };

    isolated(|| {
        let session = session();
        let chat = add_chat(&session, ME);
        let mut td_message = message(ME, 1, DAY, 0, text("pick one"));
        td_message.reply_markup = Some(markup());
        // Through the cache of the chat, which routes the updates; the
        // history keeps the messages alive.
        let _history = model::ChatHistoryModel::new(&chat);
        new_message(&session, td_message);
        new_message(&session, message(ME, 2, DAY, 0, text("plain")));
        let with_keyboard = chat.message(1).unwrap();
        let plain = chat.message(2).unwrap();

        let keyboard = InlineKeyboard::default();
        keyboard.set_message(Some(&plain));
        assert!(!keyboard.is_visible(), "no keyboard, nothing shown");

        keyboard.set_message(Some(&with_keyboard));
        assert!(keyboard.is_visible());
        let rows = buttons(&keyboard);
        assert_eq!(rows.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(rows[0][0].tooltip_text().as_deref(), Some("Callback"));
        // A link button shows where it leads.
        assert_eq!(
            rows[0][1].tooltip_text().as_deref(),
            Some("https://example.com/137")
        );

        // Copying text: the toast needs an overlay.
        let overlay = adw::ToastOverlay::new();
        overlay.set_child(Some(&keyboard));
        let window = gtk::Window::new();
        window.set_child(Some(&overlay));
        rows[1][0].emit_clicked();
        // The button acts in a task spawned on the context of the test.
        let context = glib::MainContext::ref_thread_default();
        while context.iteration(false) {}
        let copied = context.block_on(keyboard.clipboard().read_text_future());
        assert_eq!(copied.ok().flatten().as_deref(), Some("copied 137"));
        window.destroy();

        // The bot removes the keyboard by editing the message.
        session.handle_update(tdlib::enums::Update::MessageEdited(
            tdlib::types::UpdateMessageEdited {
                chat_id: ME,
                message_id: 1,
                edit_date: DAY + 1,
                reply_markup: None,
            },
        ));
        assert!(!keyboard.is_visible());
        assert!(buttons(&keyboard).is_empty());

        // ... and brings it back.
        session.handle_update(tdlib::enums::Update::MessageEdited(
            tdlib::types::UpdateMessageEdited {
                chat_id: ME,
                message_id: 1,
                edit_date: DAY + 2,
                reply_markup: Some(markup()),
            },
        ));
        assert_eq!(buttons(&keyboard).len(), 2);
        keyboard.set_message(None);
        assert!(!keyboard.is_visible());

        // In the history the keyboard sits below the content of its message.
        let row = ui::MessageRow::new(with_keyboard.upcast_ref());
        let column = row.last_child().unwrap();
        let in_row = column
            .last_child()
            .and_downcast::<InlineKeyboard>()
            .unwrap();
        assert!(in_row.is_visible());
        assert!(column.first_child().unwrap().is::<ui::MessageText>());
        let row = ui::MessageRow::new(plain.upcast_ref());
        let in_row = row
            .last_child()
            .and_then(|column| column.last_child())
            .and_downcast::<InlineKeyboard>()
            .unwrap();
        assert!(!in_row.is_visible());
    });
}
