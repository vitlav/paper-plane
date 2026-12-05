use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use anyhow::anyhow;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use super::bot_keyboard;
use super::bot_keyboard::ReplyKeyboard;
use crate::expressions;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::types::MessageId;
use crate::ui;
use crate::utils;

const PHOTO_MIME_TYPES: &[&str] = &["image/png", "image/jpeg"];

/// The file extension of a photo pasted from the clipboard, by its mime type.
fn clipboard_image_extension(mime: &str) -> Option<&'static str> {
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        _ => None,
    }
}

/// The path of a file to send, which TDLib takes as a UTF-8 string: `None`
/// for a file without a local path (a remote location) or with a path that is
/// not UTF-8.
fn local_utf8_path(file: &gio::File) -> Option<String> {
    file.path()?.into_os_string().into_string().ok()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ChatActionBarState {
    #[default]
    Composing,
    Replying(i64),
    Editing(i64),
}

impl ChatActionBarState {
    fn replying(&self) -> i64 {
        match self {
            Self::Replying(message_id) => *message_id,
            _ => 0,
        }
    }
}

/// The text that sends `command`: `/command`, or `/command@bot` when it has
/// to name its bot.
pub(crate) fn command_text(command: &str, bot_username: Option<&str>) -> String {
    match bot_username {
        Some(username) if !username.is_empty() => format!("/{command}@{username}"),
        _ => format!("/{command}"),
    }
}

/// What the user typed after the slash of a command, if the text is just
/// the beginning of a command: `/`, then letters, digits and underscores, and
/// possibly `@` and the beginning of the name of a bot.
pub(crate) fn command_prefix(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('/')?;
    let (name, bot) = match rest.split_once('@') {
        Some((name, bot)) => (name, Some(bot)),
        None => (rest, None),
    };
    let is_word = |part: &str| part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (is_word(name) && bot.is_none_or(is_word)).then_some(name)
}

/// Whether a command starts with `prefix`, ignoring case, as in Telegram.
fn command_matches(command: &str, prefix: &str) -> bool {
    command
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// A row of a list of commands: the command, and below its description.
fn command_row(command: &tdlib::types::BotCommand) -> gtk::Box {
    let name = gtk::Label::builder()
        .label(format!("/{}", command.command))
        .xalign(0.0)
        .css_classes(["heading"])
        .build();
    let row_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    row_box.append(&name);
    if !command.description.is_empty() {
        let description = gtk::Label::builder()
            .label(&command.description)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(40)
            .css_classes(["dim-label"])
            .build();
        row_box.append(&description);
    }
    row_box
}

/// The commands of the bots of a group, with their bots, in the order of
/// the bots. The commands of a bot that is not loaded yet are left out.
fn group_bot_commands(
    session: &model::ClientStateSession,
    bot_commands: Vec<tdlib::types::BotCommands>,
) -> Vec<(model::User, tdlib::types::BotCommand)> {
    bot_commands
        .into_iter()
        .filter_map(|commands| Some((session.try_user(commands.bot_user_id)?, commands)))
        .flat_map(|(bot, commands)| {
            commands
                .commands
                .into_iter()
                .map(move |command| (bot.clone(), command))
        })
        .collect()
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/chat_action_bar.ui")]
    pub(crate) struct ChatActionBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        /// The forum topic that the messages are sent to, if any.
        pub(super) topic: RefCell<Option<model::ForumTopic>>,
        pub(super) chat_action_in_cooldown: Cell<bool>,
        pub(super) state: Cell<ChatActionBarState>,
        pub(super) emoji_chooser: RefCell<Option<gtk::EmojiChooser>>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) basic_group_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) supergroup_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        /// The message whose one-time keyboard the user used (or hid), so
        /// that it is not shown again.
        pub(super) used_keyboard_message_id: Cell<MessageId>,
        /// The message whose reply request was honoured already, so that
        /// cancelling the reply does not bring it back.
        pub(super) forced_reply_message_id: Cell<MessageId>,
        #[template_child]
        pub(super) reply_keyboard_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) reply_keyboard: TemplateChild<ReplyKeyboard>,
        #[template_child]
        pub(super) reply_keyboard_button: TemplateChild<gtk::ToggleButton>,
        /// The bot of the chat whose menu button is shown, and the handler of
        /// its changes.
        pub(super) menu_bot: RefCell<Option<(model::User, Vec<glib::SignalHandlerId>)>>,
        /// The commands of the bots of the chat, as shown in the commands
        /// menu, with their bots.
        pub(super) bot_commands: RefCell<Vec<(model::User, tdlib::types::BotCommand)>>,
        /// Counts the chats set, so that the commands of a group that arrive
        /// after another chat was opened are dropped.
        pub(super) bot_commands_generation: Cell<u32>,
        #[template_child]
        pub(super) bot_commands_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub(super) bot_commands_list: TemplateChild<gtk::ListBox>,
        /// The indices in `bot_commands` of the suggested commands.
        pub(super) suggested_commands: RefCell<Vec<usize>>,
        #[template_child]
        pub(super) command_suggestions_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) command_suggestions_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub(super) bot_menu_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) bot_menu_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) top_bar_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) top_bar_image: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) top_bar_title_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) top_bar_message_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) message_entry: TemplateChild<ui::MessageEntry>,
        #[template_child]
        pub(super) send_message_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) select_file_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) restriction_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) mute_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) action_bar_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) auto_delete_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatActionBar {
        const NAME: &'static str = "PaplChatActionBar";
        type Type = super::ChatActionBar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            ReplyKeyboard::ensure_type();
            klass.bind_template();

            klass.install_action(
                "chat-action-bar.cancel-action",
                None,
                move |widget, _, _| {
                    widget.cancel_action();
                },
            );
            klass.install_action_async(
                "chat-action-bar.select-file",
                None,
                |widget, _, _| async move {
                    widget.select_file().await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.send-message",
                None,
                |widget, _, _| async move {
                    if let ChatActionBarState::Editing(_) = widget.imp().state.get() {
                        widget.edit_message().await;
                    } else {
                        widget.send_text_message().await;
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.join-chat",
                None,
                |widget, _, _| async move {
                    let chat = widget.chat().unwrap();
                    match tdlib::functions::join_chat(chat.id(), chat.session_().client_().id())
                        .await
                    {
                        Ok(_) => {
                            let sidebar = utils::ancestor::<_, ui::Sidebar>(&widget);
                            // Select chat recently joined by the user
                            sidebar.set_selected_chat(Some(&chat));
                        }
                        Err(e) => {
                            log::warn!("Failed to join chat: {e:?}");
                            utils::show_toast(
                                &widget,
                                gettext_f("Failed to join chat: {error}", &[("error", &e.message)]),
                            );
                        }
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.toggle-mute",
                None,
                |widget, _, _| async move {
                    widget.toggle_mute().await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.unblock-chat",
                None,
                |widget, _, _| async move {
                    let chat = widget.chat().unwrap();
                    if let model::ChatType::Private(user) = chat.chat_type() {
                        let message_sender =
                            tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                                user_id: user.id(),
                            });
                        let result = tdlib::functions::set_message_sender_block_list(
                            message_sender,
                            None,
                            chat.session_().client_().id(),
                        )
                        .await;
                        if let Err(e) = result {
                            log::warn!("Failed to unblock user: {:?}", e);
                        }
                    }
                },
            )
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatActionBar {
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
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.obj().set_chat(value.get().unwrap()),
                "topic" => self.obj().set_topic(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                "topic" => self.obj().topic().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.layout_manager()
                .and_then(|l| l.downcast::<gtk::BoxLayout>().ok())
                .unwrap()
                .set_orientation(gtk::Orientation::Vertical);

            self.message_entry.connect_formatted_text_notify(clone!(
                #[weak]
                obj,
                move |message_entry, _| {
                    // Enable the send-message action only when the message entry contains
                    // at least one non-whitespace character
                    let should_enable = message_entry
                        .formatted_text()
                        .map(|f| f.0.text.contains(|c: char| !c.is_whitespace()))
                        .unwrap_or_default();
                    obj.action_set_enabled("chat-action-bar.send-message", should_enable);
                    obj.update_command_suggestions();

                    // Send typing action
                    utils::spawn(clone!(
                        #[weak]
                        obj,
                        async move {
                            obj.send_chat_action(tdlib::enums::ChatAction::Typing).await;
                        }
                    ));
                }
            ));

            self.message_entry.connect_paste_clipboard(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.handle_paste_action();
                }
            ));

            self.message_entry.connect_emoji_button_press(clone!(
                #[weak]
                obj,
                move |_, button| {
                    obj.show_emoji_chooser(&button);
                }
            ));

            // The message entry is always empty at this point, so disable the
            // send-message action
            obj.action_set_enabled("chat-action-bar.send-message", false);

            self.message_entry.connect_activate(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.activate_action("chat-action-bar.send-message", None)
                        .unwrap()
                }
            ));

            self.reply_keyboard.connect_activated(clone!(
                #[weak]
                obj,
                move |button| obj.activate_reply_keyboard_button(button)
            ));

            self.bot_commands_list.connect_row_activated(clone!(
                #[weak]
                obj,
                move |_, row| obj.activate_bot_command(row.index())
            ));
            self.command_suggestions_list.connect_row_activated(clone!(
                #[weak]
                obj,
                move |_, row| obj.activate_command_suggestion(row.index())
            ));

            self.bot_menu_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| obj.open_bot_menu()
            ));

            obj.create_signal_groups();
        }

        fn dispose(&self) {
            if let Some((bot, handlers)) = self.menu_bot.take() {
                for handler in handlers {
                    bot.disconnect(handler);
                }
            }
            self.auto_delete_label.unparent();
            self.top_bar_revealer.unparent();
            self.reply_keyboard_revealer.unparent();
            self.command_suggestions_revealer.unparent();
            self.action_bar_stack.unparent();
            if let Some(emoji_chooser) = self.emoji_chooser.take() {
                emoji_chooser.unparent();
            }
        }
    }

    impl WidgetImpl for ChatActionBar {}
}

glib::wrapper! {
    pub(crate) struct ChatActionBar(ObjectSubclass<imp::ChatActionBar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatActionBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatActionBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn create_signal_groups(&self) {
        let imp = self.imp();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("notification-settings"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("reply-markup-message"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_reply_keyboard();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("message-auto-delete-time"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_auto_delete_notice();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("block-list"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        imp.chat_signal_group.set(chat_signal_group).unwrap();

        let basic_group_signal_group = glib::SignalGroup::new::<model::BasicGroup>();
        basic_group_signal_group.connect_notify_local(
            Some("status"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        imp.basic_group_signal_group
            .set(basic_group_signal_group)
            .unwrap();

        let supergroup_signal_group = glib::SignalGroup::new::<model::Supergroup>();
        supergroup_signal_group.connect_notify_local(
            Some("status"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        imp.supergroup_signal_group
            .set(supergroup_signal_group)
            .unwrap();
    }

    fn cancel_action(&self) {
        use ChatActionBarState::*;

        if let Editing(_) = self.imp().state.get() {
            // If we were editing, go back to the previous state by loading the
            // draft message if we have one, otherwise just reset everything
            // and go back to the "Composing" state.
            if let Some(draft_message) = self.chat().and_then(|c| c.draft_message()) {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }
        } else {
            // We were probably replying, so just go back to "Composing" state
            self.set_state(Composing);
        }
    }

    fn set_state(&self, state: ChatActionBarState) {
        let imp = self.imp();
        if imp.state.get() == state {
            return;
        }

        // If we were editing, reset the message entry
        if let ChatActionBarState::Editing(_) = imp.state.get() {
            self.imp().message_entry.set_formatted_text(None);
        }

        // If the new state is "Editing", save the current
        // message composition state as draft message first
        if let ChatActionBarState::Editing(_) = state {
            utils::block_on(self.save_message_as_draft());
        }

        imp.state.set(state);

        self.update_top_bar();
        self.update_send_button();

        if let ChatActionBarState::Editing(message_id) = state {
            self.load_message_to_edit(message_id);
        }
    }

    fn update_top_bar(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Composing => {
                imp.top_bar_title_label.set_text(None);
                imp.top_bar_message_label.set_text(None);
                imp.top_bar_revealer.set_reveal_child(false);
            }
            Replying(message_id) => {
                // TODO: Use TDLib to retrieve the message if we don't have it locally
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    // TODO: Make these labels auto update
                    imp.top_bar_title_label
                        .set_text(Some(&strings::message_sender(&message.sender(), true)));
                    imp.top_bar_message_label
                        .set_text(Some(&strings::message_content(&message)));
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    imp.top_bar_message_label
                        .set_text(Some(&gettext("Deleted Message")));
                }

                imp.top_bar_image
                    .set_icon_name(Some("mail-reply-sender-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
            Editing(message_id) => {
                // TODO: Use TDLib to retrieve the message if we don't have it locally
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    imp.top_bar_title_label
                        .set_text(Some(&gettext("Edit Message")));
                    imp.top_bar_message_label
                        .set_text(Some(&strings::message_content(&message)));
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    imp.top_bar_message_label
                        .set_text(Some(&gettext("Deleted Message")));
                }

                imp.top_bar_image.set_icon_name(Some("edit-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
        }
    }

    fn update_send_button(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Editing(_) => {
                imp.send_message_button.set_icon_name("done-symbolic");
            }
            _ => {
                imp.send_message_button.set_icon_name("go-up-symbolic");
            }
        }
    }

    fn load_message_to_edit(&self, id: MessageId) {
        if let Some(chat) = self.chat() {
            let client_id = chat.session_().client_().id();

            if let Some(message) = chat.message(id) {
                match message.content().0 {
                    tdlib::enums::MessageContent::MessageText(data) => {
                        utils::block_on(async move {
                            let markdown_text = match tdlib::functions::get_markdown_text(
                                data.text.clone(),
                                client_id,
                            )
                            .await
                            {
                                Ok(tdlib::enums::FormattedText::FormattedText(text)) => text,
                                Err(e) => {
                                    log::warn!("Failed to get the Markdown of a message: {e:?}");
                                    data.text
                                }
                            };

                            self.imp()
                                .message_entry
                                .set_formatted_text(Some(model::BoxedFormattedText(markdown_text)));
                        });
                    }
                    _ => unimplemented!(),
                }
            }
        }
    }

    fn reset(&self) {
        self.set_state(ChatActionBarState::Composing);
        self.imp().message_entry.set_formatted_text(None);
    }

    async fn compose_text_message(&self) -> Option<tdlib::enums::InputMessageContent> {
        if let Some(formatted_text) = self.imp().message_entry.as_markdown().await {
            let content = tdlib::types::InputMessageText {
                text: formatted_text,
                link_preview_options: None,
                clear_draft: true,
            };

            Some(tdlib::enums::InputMessageContent::InputMessageText(content))
        } else {
            None
        }
    }

    fn show_emoji_chooser(&self, parent: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        let mut emoji_chooser = imp.emoji_chooser.borrow_mut();
        if emoji_chooser.is_none() {
            let chooser = gtk::EmojiChooser::new();
            chooser.set_parent(parent);
            chooser.connect_emoji_picked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, emoji| {
                    obj.imp().message_entry.insert_at_cursor(emoji);
                }
            ));
            chooser.connect_hide(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.imp().message_entry.grab_focus();
                }
            ));
            *emoji_chooser = Some(chooser);
        }
        emoji_chooser.as_ref().unwrap().popup();
    }

    async fn select_file(&self) {
        let dialog = gtk::FileDialog::new();
        let filter = gtk::FileFilter::new();
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        let parent = self.root().and_downcast::<gtk::Window>().unwrap();

        filter.set_name(Some(&gettext("Images")));
        for mime in PHOTO_MIME_TYPES {
            filter.add_mime_type(mime);
        }

        filters.append(&filter);
        dialog.set_filters(Some(&filters));

        if let Ok(file) = dialog.open_future(Some(&parent)).await {
            let Some(path) = local_utf8_path(&file) else {
                log::warn!(
                    "Cannot send {}: not a local file with a UTF-8 path",
                    file.uri()
                );
                return;
            };
            let chat = self.chat().unwrap();

            ui::SendMediaWindow::new(
                &parent,
                &chat,
                self.message_topic(),
                path,
                self.imp().state.get().replying(),
            )
            .present();
        }
    }

    async fn edit_message(&self) {
        if let Some(chat) = self.chat() {
            if let ChatActionBarState::Editing(message_id) = self.imp().state.get() {
                if let Some(message) = self.compose_text_message().await {
                    let client_id = chat.session_().client_().id();
                    let chat_id = chat.id();

                    let result = tdlib::functions::edit_message_text(
                        chat_id, message_id, message, client_id,
                    )
                    .await;
                    if let Err(e) = result {
                        log::warn!("Error editing a text message: {:?}", e);
                    }

                    self.cancel_action();
                }
            }
        }
    }

    async fn send_text_message(&self) {
        if let Some(chat) = self.chat() {
            if let Some(message) = self.compose_text_message().await {
                let client_id = chat.session_().client_().id();
                let chat_id = chat.id();
                let message_id = match self.imp().state.get() {
                    ChatActionBarState::Replying(id) => id,
                    _ => 0,
                };
                let reply_to = if message_id != 0 {
                    Some(tdlib::enums::InputMessageReplyTo::Message(
                        tdlib::types::InputMessageReplyToMessage {
                            message_id,
                            quote: None,
                            checklist_task_id: 0,
                            poll_option_id: String::new(),
                        },
                    ))
                } else {
                    None
                };

                // Send the message
                let result = tdlib::functions::send_message(
                    chat_id,
                    self.message_topic(),
                    reply_to,
                    None,
                    message,
                    client_id,
                )
                .await;
                if let Err(e) = result {
                    log::warn!("Error sending a message: {:?}", e);
                }

                self.reset();
            }
        }
    }

    fn is_chat_muted(&self) -> bool {
        let chat = self.chat().unwrap();
        let notifications = chat.notification_settings().0;
        if notifications.use_default_mute_for {
            chat.session_()
                .channel_chats_notification_settings()
                .0
                .mute_for
                != 0
        } else {
            notifications.mute_for != 0
        }
    }

    async fn toggle_mute(&self) {
        let chat = self.chat().unwrap();
        let mut notifications = chat.clone().notification_settings().0;
        let default = chat.session_().channel_chats_notification_settings().0;
        if default.mute_for == notifications.mute_for {
            notifications.use_default_mute_for = false;
            if notifications.mute_for == 0 {
                let now = glib::DateTime::now_utc().unwrap().to_unix() as i32;
                notifications.mute_for = i32::MAX - now
            } else {
                notifications.mute_for = 0
            }
        } else {
            notifications.use_default_mute_for = true;
        }

        let result = tdlib::functions::set_chat_notification_settings(
            chat.id(),
            notifications.clone(),
            chat.session_().client_().id(),
        )
        .await;
        if let Err(e) = result {
            log::warn!("Failed to unmute/mute chat: {:?}", e);
        }
    }

    /// Saves the message that is composed as the draft of the chat, or of
    /// its topic.
    ///
    /// The state is taken when this is called, not when the returned future
    /// runs, as the chat or the topic may change in between.
    fn save_message_as_draft(&self) -> impl std::future::Future<Output = ()> + 'static {
        let imp = self.imp();
        let chat = self.chat();
        let topic = self.message_topic();
        let text = imp.message_entry.formatted_text().map(|text| text.0);
        let reply_to_message_id = if let ChatActionBarState::Replying(id) = imp.state.get() {
            id
        } else {
            0
        };

        async move {
            let Some(chat) = chat else {
                return;
            };
            let Ok(client_id) = chat.client_id() else {
                return;
            };
            let reply_to = if reply_to_message_id != 0 {
                Some(tdlib::enums::InputMessageReplyTo::Message(
                    tdlib::types::InputMessageReplyToMessage {
                        message_id: reply_to_message_id,
                        quote: None,
                        checklist_task_id: 0,
                        poll_option_id: String::new(),
                    },
                ))
            } else {
                None
            };
            let text = match text {
                Some(text) => Some(
                    tdlib::functions::parse_markdown(text.clone(), client_id)
                        .await
                        .map(|tdlib::enums::FormattedText::FormattedText(text)| text)
                        .unwrap_or(text),
                ),
                None => None,
            };
            let draft_message = text.map(|text| tdlib::types::DraftMessage {
                reply_to,
                date: glib::DateTime::now_local().unwrap().to_unix() as i32,
                content: tdlib::enums::DraftMessageContent::Text(
                    tdlib::types::DraftMessageContentText {
                        text,
                        link_preview_options: None,
                    },
                ),
                effect_id: 0,
                suggested_post_info: None,
            });

            // Save draft message
            let result = tdlib::functions::set_chat_draft_message(
                chat.id(),
                topic,
                draft_message,
                client_id,
            )
            .await;
            if let Err(e) = result {
                log::warn!("Error setting a draft message: {:?}", e);
            }
        }
    }
}

impl ChatActionBar {
    fn load_draft_message(&self, message: model::BoxedDraftMessage) {
        let imp = self.imp();

        if let Some(tdlib::enums::InputMessageReplyTo::Message(reply_to)) = &message.0.reply_to {
            self.set_state(ChatActionBarState::Replying(reply_to.message_id));
        } else {
            self.set_state(ChatActionBarState::Composing);
        }

        if let tdlib::enums::DraftMessageContent::Text(content) = message.0.content {
            imp.message_entry
                .set_formatted_text(Some(model::BoxedFormattedText(content.text)));
        } else {
            log::warn!("Unexpected draft message type: {:?}", message.0.content);
            imp.message_entry.set_formatted_text(None);
        }
    }

    async fn send_chat_action(&self, action: tdlib::enums::ChatAction) {
        let imp = self.imp();
        if imp.chat_action_in_cooldown.get() {
            return;
        }

        if let Some(chat) = self.chat() {
            let client_id = chat.session_().client_().id();
            let chat_id = chat.id();

            // Enable chat action cooldown right away
            imp.chat_action_in_cooldown.set(true);

            // Send typing action
            let result = tdlib::functions::send_chat_action(
                chat_id,
                self.message_topic(),
                Some(action),
                client_id,
            )
            .await;
            if result.is_ok() {
                glib::timeout_add_seconds_local_once(
                    5,
                    clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move || {
                            obj.imp().chat_action_in_cooldown.set(false);
                        }
                    ),
                );
            } else {
                imp.chat_action_in_cooldown.set(false);
            }
        }
    }

    pub(crate) fn handle_paste_action(&self) {
        if let Some(chat) = self.chat() {
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    if let Err(e) = obj.handle_image_clipboard(chat).await {
                        log::warn!("Error on pasting an image: {:?}", e);
                    }
                }
            ));
        }
    }

    async fn handle_image_clipboard(&self, chat: model::Chat) -> Result<(), anyhow::Error> {
        if let Ok((stream, mime)) = self
            .clipboard()
            .read_future(PHOTO_MIME_TYPES, glib::Priority::DEFAULT)
            .await
        {
            let extension = clipboard_image_extension(&mime)
                .ok_or_else(|| anyhow!("Unsupported clipboard image mime type: {mime}"))?;

            let temp_dir = utils::temp_dir()
                .ok_or_else(|| anyhow!("The temporary directory doesn't exist"))?;
            let path = temp_dir.join("clipboard").with_extension(extension);

            save_stream_to_file(stream, &path).await?;

            let parent = self.root().and_downcast().unwrap();
            let path = path
                .to_str()
                .ok_or_else(|| anyhow!("The temporary path {path:?} is not UTF-8"))?
                .to_owned();
            ui::SendMediaWindow::new(
                &parent,
                &chat,
                self.message_topic(),
                path,
                self.imp().state.get().replying(),
            )
            .present();
        }

        Ok(())
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.borrow().clone()
    }

    /// The topic of the messages that are sent, for TDLib requests.
    fn message_topic(&self) -> Option<tdlib::enums::MessageTopic> {
        self.topic().map(|topic| topic.message_topic())
    }

    /// Sends the messages to the forum topic `topic` of the chat. The draft
    /// of the previous topic is saved, and the one of `topic` is loaded.
    fn set_topic(&self, topic: Option<&model::ForumTopic>) {
        if self.topic().as_ref() == topic {
            return;
        }

        utils::spawn(self.save_message_as_draft());

        self.imp().topic.replace(topic.cloned());

        let draft_message = match topic {
            Some(topic) => topic.draft_message(),
            None => self.chat().and_then(|chat| chat.draft_message()),
        };
        match draft_message {
            Some(draft_message) => self.load_draft_message(draft_message),
            None => self.reset(),
        }
        self.imp().chat_action_in_cooldown.set(false);

        self.notify("topic");
    }

    fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }

        utils::spawn(self.save_message_as_draft());

        let imp = self.imp();
        // A topic belongs to one chat.
        if imp.topic.replace(None).is_some() {
            self.notify("topic");
        }
        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        if let Some(chat) = chat {
            if let Some(draft_message) = chat.draft_message() {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }

            imp.chat_action_in_cooldown.set(false);

            // Handle restriction_label caption
            let restriction_label_binding = expressions::restriction_expression(chat).bind(
                &*imp.restriction_label,
                "label",
                Some(chat),
            );

            bindings.push(restriction_label_binding);
        }

        imp.chat.set(chat);

        self.update_stack_page();
        self.update_signal_groups();

        imp.used_keyboard_message_id.set(0);
        imp.forced_reply_message_id.set(0);
        drop(bindings);
        self.update_reply_keyboard();
        self.set_menu_bot(chat);
        if let Some(chat) = chat {
            utils::spawn(clone!(
                #[weak]
                chat,
                async move {
                    chat.load_reply_markup_message().await;
                }
            ));
        }

        self.notify("chat");
    }

    /// Puts the cursor into the composer, if the chat has one: a channel
    /// shows a mute button instead.
    pub(crate) fn focus_composer(&self) {
        let imp = self.imp();
        if imp.action_bar_stack.visible_child_name().as_deref() == Some("entry") {
            imp.message_entry.grab_focus();
        }
    }

    /// Replaces the text of the composer, e.g. with an inline query, and
    /// focuses it.
    pub(crate) fn set_composer_text(&self, text: &str) {
        let imp = self.imp();
        imp.message_entry
            .set_formatted_text(Some(model::BoxedFormattedText(
                tdlib::types::FormattedText {
                    text: text.to_owned(),
                    entities: Vec::new(),
                },
            )));
        imp.message_entry.grab_focus();
    }

    /// Shows the reply keyboard of the chat, or handles its reply request.
    fn update_reply_keyboard(&self) {
        let imp = self.imp();
        let message = self.chat().and_then(|chat| chat.reply_markup_message());
        let markup = message
            .as_ref()
            .and_then(model::Message::reply_markup)
            .map(|markup| markup.0);
        let message_id = message.as_ref().map(model::Message::id).unwrap_or_default();

        let mut placeholder = String::new();
        let mut rows = Vec::new();
        let mut one_time = false;
        match markup {
            Some(tdlib::enums::ReplyMarkup::ShowKeyboard(data)) => {
                placeholder = data.input_field_placeholder;
                rows = data.rows;
                one_time = data.one_time;
            }
            Some(tdlib::enums::ReplyMarkup::ForceReply(data)) => {
                placeholder = data.input_field_placeholder;
                if imp.forced_reply_message_id.replace(message_id) != message_id
                    && imp.state.get() == ChatActionBarState::Composing
                {
                    self.set_state(ChatActionBarState::Replying(message_id));
                }
            }
            _ => {}
        }

        let has_keyboard = !rows.is_empty();
        imp.reply_keyboard.set_rows(rows);
        imp.reply_keyboard_button.set_visible(has_keyboard);
        imp.reply_keyboard_revealer.set_reveal_child(
            has_keyboard && !(one_time && imp.used_keyboard_message_id.get() == message_id),
        );

        imp.message_entry
            .set_placeholder_text(Some(&if placeholder.is_empty() {
                gettext("Message")
            } else {
                placeholder
            }));
    }

    /// Follows the menu button of the bot of a private chat.
    fn set_menu_bot(&self, chat: Option<&model::Chat>) {
        let imp = self.imp();
        if let Some((bot, handlers)) = imp.menu_bot.take() {
            for handler in handlers {
                bot.disconnect(handler);
            }
        }
        imp.bot_commands_generation
            .set(imp.bot_commands_generation.get().wrapping_add(1));
        self.set_bot_commands(Vec::new());

        let bot = chat.and_then(|chat| match chat.chat_type() {
            model::ChatType::Private(user) if user.is_bot() => Some(user),
            _ => None,
        });
        if let Some(bot) = bot {
            let handlers = vec![
                bot.connect_bot_menu_button_notify(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.update_bot_menu_button()
                )),
                bot.connect_bot_commands_notify(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |bot| obj.set_bot_commands(
                        bot.bot_commands()
                            .0
                            .into_iter()
                            .map(|command| (bot.clone(), command))
                            .collect()
                    )
                )),
            ];
            imp.menu_bot.replace(Some((bot.clone(), handlers)));
            self.set_bot_commands(
                bot.bot_commands()
                    .0
                    .into_iter()
                    .map(|command| (bot.clone(), command))
                    .collect(),
            );
            utils::spawn(async move { bot.load_full_info().await });
        } else if let Some(chat) = chat {
            self.load_group_bot_commands(chat);
        }
        self.update_bot_menu_button();
    }

    /// Loads the commands of the bots of a group, once per opening.
    fn load_group_bot_commands(&self, chat: &model::Chat) {
        let Ok(client_id) = chat.client_id() else {
            return;
        };
        let request = match chat.chat_type() {
            model::ChatType::BasicGroup(group) => {
                let id = group.id();
                futures::future::Either::Left(async move {
                    tdlib::functions::get_basic_group_full_info(id, client_id)
                        .await
                        .map(
                            |tdlib::enums::BasicGroupFullInfo::BasicGroupFullInfo(info)| {
                                info.bot_commands
                            },
                        )
                })
            }
            model::ChatType::Supergroup(group) if !group.is_channel() => {
                let id = group.id();
                futures::future::Either::Right(async move {
                    tdlib::functions::get_supergroup_full_info(id, client_id)
                        .await
                        .map(
                            |tdlib::enums::SupergroupFullInfo::SupergroupFullInfo(info)| {
                                info.bot_commands
                            },
                        )
                })
            }
            _ => return,
        };

        let generation = self.imp().bot_commands_generation.get();
        let session = chat.session_();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let bot_commands = match request.await {
                    Ok(bot_commands) => bot_commands,
                    Err(e) => {
                        log::warn!("Error loading the commands of the bots of a group: {e:?}");
                        return;
                    }
                };
                if obj.imp().bot_commands_generation.get() != generation {
                    return;
                }
                obj.set_bot_commands(group_bot_commands(&session, bot_commands));
            }
        ));
    }

    fn set_bot_commands(&self, commands: Vec<(model::User, tdlib::types::BotCommand)>) {
        let imp = self.imp();
        imp.bot_commands_list.remove_all();
        for (_, command) in &commands {
            imp.bot_commands_list.append(&command_row(command));
        }
        imp.bot_commands.replace(commands);
        self.update_bot_menu_button();
        self.update_command_suggestions();
    }

    /// Suggests the commands that start with what the user types after a
    /// slash, as long as that is all the composer holds.
    fn update_command_suggestions(&self) {
        let imp = self.imp();
        let text = imp
            .message_entry
            .formatted_text()
            .map(|text| text.0.text)
            .unwrap_or_default();

        let suggested: Vec<usize> = match command_prefix(&text) {
            Some(prefix) => imp
                .bot_commands
                .borrow()
                .iter()
                .enumerate()
                .filter(|(_, (_, command))| command_matches(&command.command, prefix))
                .map(|(index, _)| index)
                .collect(),
            None => Vec::new(),
        };
        if *imp.suggested_commands.borrow() == suggested {
            return;
        }

        imp.command_suggestions_list.remove_all();
        {
            let commands = imp.bot_commands.borrow();
            for index in &suggested {
                imp.command_suggestions_list
                    .append(&command_row(&commands[*index].1));
            }
        }
        imp.command_suggestions_revealer
            .set_reveal_child(!suggested.is_empty());
        imp.suggested_commands.replace(suggested);
    }

    /// Sends the suggested command of row `index`, in place of what the user
    /// typed.
    fn activate_command_suggestion(&self, index: i32) {
        let imp = self.imp();
        let Some(command_index) = usize::try_from(index)
            .ok()
            .and_then(|index| imp.suggested_commands.borrow().get(index).copied())
        else {
            return;
        };
        imp.message_entry.set_formatted_text(None);
        self.send_bot_command(command_index);
    }

    /// Sends the command of row `index` of the commands menu. In groups the
    /// command names its bot, as several bots may know it.
    fn activate_bot_command(&self, index: i32) {
        self.imp().bot_commands_button.popdown();
        if let Ok(index) = usize::try_from(index) {
            self.send_bot_command(index);
        }
    }

    /// Sends command `index` of `bot_commands`.
    fn send_bot_command(&self, index: usize) {
        let Some(chat) = self.chat() else {
            return;
        };
        let Some((bot, command)) = self.imp().bot_commands.borrow().get(index).cloned() else {
            return;
        };
        let private = matches!(chat.chat_type(), model::ChatType::Private(_));
        let text = command_text(
            &command.command,
            (!private).then(|| bot.username()).as_deref(),
        );
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move { obj.send_plain_text(text, None).await }
        ));
    }

    fn update_bot_menu_button(&self) {
        let imp = self.imp();
        let menu_button = imp
            .menu_bot
            .borrow()
            .as_ref()
            .and_then(|(bot, _)| bot.bot_menu_button());
        match menu_button {
            Some(model::BoxedBotMenuButton(button)) => {
                let text = if button.text.is_empty() {
                    gettext("Menu")
                } else {
                    button.text
                };
                imp.bot_menu_label.set_label(&text);
                imp.bot_menu_button.set_tooltip_text(Some(&text));
                imp.bot_menu_button.set_visible(true);
            }
            None => imp.bot_menu_button.set_visible(false),
        }
        // The Mini App of the menu button takes the place of the commands,
        // as in Telegram; the commands can still be typed.
        imp.bot_commands_button.set_visible(
            !imp.bot_menu_button.is_visible() && !imp.bot_commands.borrow().is_empty(),
        );
    }

    /// Opens the Mini App of the menu button of the bot.
    fn open_bot_menu(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let Some((bot, model::BoxedBotMenuButton(button))) = self
            .imp()
            .menu_bot
            .borrow()
            .as_ref()
            .and_then(|(bot, _)| bot.bot_menu_button().map(|button| (bot.clone(), button)))
        else {
            return;
        };
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let launch = super::mini_app::Launch::Chat(chat);
                super::mini_app::open(&obj, &bot, &button.url, launch).await;
            }
        ));
    }

    fn activate_reply_keyboard_button(&self, button: tdlib::types::KeyboardButton) {
        use tdlib::enums::KeyboardButtonType::*;

        let Some(chat) = self.chat() else {
            return;
        };
        let Some(message) = chat.reply_markup_message() else {
            return;
        };

        match button.r#type {
            Text => {
                let imp = self.imp();
                if let Some(model::BoxedReplyMarkup(tdlib::enums::ReplyMarkup::ShowKeyboard(
                    data,
                ))) = message.reply_markup()
                {
                    if data.one_time {
                        imp.used_keyboard_message_id.set(message.id());
                        imp.reply_keyboard_revealer.set_reveal_child(false);
                    }
                }

                // In groups, the button text answers the message with the
                // keyboard, so that a bot asking one member gets the answer
                // of that member.
                let reply_to = if matches!(chat.chat_type(), model::ChatType::Private(_)) {
                    None
                } else {
                    Some(message.id())
                };
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        obj.send_plain_text(button.text, reply_to).await;
                    }
                ));
            }
            WebApp(data) => match message.bot_user() {
                Some(bot) => {
                    let launch = super::mini_app::Launch::Keyboard {
                        button_text: button.text,
                    };
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        async move {
                            super::mini_app::open(&obj, &bot, &data.url, launch).await;
                        }
                    ));
                }
                None => bot_keyboard::show_unsupported(self),
            },
            _ => bot_keyboard::show_unsupported(self),
        }
    }

    /// Sends `text` as is, without Markdown.
    async fn send_plain_text(&self, text: String, reply_to: Option<MessageId>) {
        let Some(chat) = self.chat() else {
            return;
        };
        let Ok(client_id) = chat.client_id() else {
            return;
        };
        let reply_to = reply_to.map(|message_id| {
            tdlib::enums::InputMessageReplyTo::Message(tdlib::types::InputMessageReplyToMessage {
                message_id,
                quote: None,
                checklist_task_id: 0,
                poll_option_id: String::new(),
            })
        });
        let content =
            tdlib::enums::InputMessageContent::InputMessageText(tdlib::types::InputMessageText {
                text: tdlib::types::FormattedText {
                    text,
                    entities: Vec::new(),
                },
                link_preview_options: None,
                clear_draft: false,
            });
        if let Err(e) =
            tdlib::functions::send_message(chat.id(), None, reply_to, None, content, client_id)
                .await
        {
            log::warn!("Error sending the text of a keyboard button: {e:?}");
        }
    }

    pub(crate) fn reply_to_message_id(&self, id: MessageId) {
        self.set_state(ChatActionBarState::Replying(id));
    }

    pub(crate) fn edit_message_id(&self, id: MessageId) {
        self.set_state(ChatActionBarState::Editing(id));
    }

    fn update_stack_page(&self) {
        if let Some(chat) = self.chat() {
            let imp = self.imp();

            match chat.chat_type() {
                model::ChatType::Private(user) => {
                    let is_deleted = matches!(user.user_type().0, tdlib::enums::UserType::Deleted);
                    let is_blocked = chat.is_blocked();
                    if is_deleted {
                        // TODO: Add delete chat button
                        imp.action_bar_stack.set_visible_child_name("entry");
                    } else if is_blocked {
                        imp.action_bar_stack.set_visible_child_name("unblock");
                    } else if chat.is_replies_chat() {
                        imp.action_bar_stack.set_visible_child_name("mute");

                        if self.is_chat_muted() {
                            imp.mute_button.set_label(&gettext("Unmute"));
                        } else {
                            imp.mute_button.set_label(&gettext("Mute"));
                        }
                    } else {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                }
                model::ChatType::Secret(secret) => {
                    let is_closed = matches!(secret.state(), model::SecretChatState::Closed);
                    let is_blocked = chat.is_blocked();
                    if is_closed {
                        // TODO: Add delete chat button
                        imp.action_bar_stack.set_visible_child_name("entry");
                    } else if is_blocked {
                        imp.action_bar_stack.set_visible_child_name("unblock");
                    } else {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                }
                model::ChatType::Supergroup(data) if data.is_channel() => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Creator(_)
                    | tdlib::enums::ChatMemberStatus::Administrator(_) => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("mute");

                        if self.is_chat_muted() {
                            imp.mute_button.set_label(&gettext("Unmute"));
                        } else {
                            imp.mute_button.set_label(&gettext("Mute"));
                        }
                    }
                },
                model::ChatType::Supergroup(data) => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Restricted(data)
                        if !data.permissions.can_send_basic_messages =>
                    {
                        imp.action_bar_stack.set_visible_child_name("restricted");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                },
                model::ChatType::BasicGroup(data) => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Restricted(_) => {
                        imp.action_bar_stack.set_visible_child_name("restricted");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                },
            }
        }
        self.update_auto_delete_notice();
    }

    /// The notice of how soon the messages are deleted, if it is shown.
    pub(crate) fn auto_delete_notice(&self) -> Option<glib::GString> {
        let label = &self.imp().auto_delete_label;
        label.is_visible().then(|| label.label())
    }

    /// Shows how soon the messages are deleted above the composer, in a chat
    /// whose messages are deleted automatically.
    fn update_auto_delete_notice(&self) {
        let imp = self.imp();
        let time = self
            .chat()
            .map_or(0, |chat| chat.message_auto_delete_time());
        let shown =
            time > 0 && imp.action_bar_stack.visible_child_name().as_deref() == Some("entry");
        if shown {
            imp.auto_delete_label
                .set_label(&strings::auto_delete_notice(time));
        }
        imp.auto_delete_label.set_visible(shown);
    }

    fn update_signal_groups(&self) {
        let imp = self.imp();

        let chat = self.chat();
        imp.chat_signal_group
            .get()
            .unwrap()
            .set_target(chat.as_ref());

        let basic_group = chat
            .as_ref()
            .and_then(|c| c.chat_type().basic_group().cloned());
        imp.basic_group_signal_group
            .get()
            .unwrap()
            .set_target(basic_group.as_ref());

        let supergroup = chat.and_then(|c| c.chat_type().supergroup().cloned());
        imp.supergroup_signal_group
            .get()
            .unwrap()
            .set_target(supergroup.as_ref());
    }
}

async fn save_stream_to_file(
    stream: gio::InputStream,
    path: impl AsRef<std::path::Path>,
) -> Result<(), glib::Error> {
    let file = gio::File::for_path(path);
    let file_stream = file
        .replace_future(
            None,
            false,
            gio::FileCreateFlags::REPLACE_DESTINATION,
            glib::Priority::DEFAULT,
        )
        .await?;

    file_stream
        .splice_future(
            &stream,
            gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET,
            glib::Priority::DEFAULT,
        )
        .await?;

    Ok(())
}

/// Restoring the draft of a chat (6a322b1f, DraftMessageContent::Text), see
/// `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    use crate::model::test_support::*;

    eprintln!("drafts in the composer");

    isolated(|| {
        let session = session();
        let with_draft = add_chat(&session, ME);
        set_draft(&session, ME, "half-written message");
        add_user(&session, 42);
        let without_draft = add_private_chat(&session, 42, 42, "Alice");

        let bar: ChatActionBar = glib::Object::new();
        let entry_text = |bar: &ChatActionBar| {
            bar.imp()
                .message_entry
                .formatted_text()
                .map(|t| t.0.text)
                .unwrap_or_default()
        };

        bar.set_property("chat", &with_draft);
        assert_eq!(entry_text(&bar), "half-written message");

        bar.set_property("chat", &without_draft);
        assert_eq!(entry_text(&bar), "");

        // Nobody writes to the Replies chat: it has a mute button instead of
        // the composer (#467).
        eprintln!("mute bar of the Replies chat");
        let stack = |bar: &ChatActionBar| bar.imp().action_bar_stack.visible_child_name();
        let mute_label = |bar: &ChatActionBar| bar.imp().mute_button.label();
        add_user(&session, REPLIES);
        let replies = add_private_chat(&session, REPLIES, REPLIES, "Replies");
        bar.set_property("chat", &replies);
        assert_eq!(stack(&bar).as_deref(), Some("mute"));
        assert_eq!(mute_label(&bar).as_deref(), Some(gettext("Mute").as_str()));

        let mut muted = notification_settings();
        muted.use_default_mute_for = false;
        muted.mute_for = 137;
        session.handle_update(tdlib::enums::Update::ChatNotificationSettings(
            tdlib::types::UpdateChatNotificationSettings {
                chat_id: REPLIES,
                notification_settings: muted,
            },
        ));
        bar.set_property("chat", &without_draft);
        assert_eq!(stack(&bar).as_deref(), Some("entry"));
        bar.set_property("chat", &replies);
        assert_eq!(
            mute_label(&bar).as_deref(),
            Some(gettext("Unmute").as_str())
        );

        eprintln!("reply keyboards of bots in the composer");
        let imp = bar.imp();
        bar.set_property("chat", &without_draft);
        let set_markup = |id: MessageId, markup: Option<tdlib::enums::ReplyMarkup>| {
            let reply_markup_message = markup.map(|markup| {
                let mut message = message(42, id, DAY, 0, text("keyboard"));
                message.reply_markup = Some(markup);
                message
            });
            session.handle_update(tdlib::enums::Update::ChatReplyMarkup(
                tdlib::types::UpdateChatReplyMarkup {
                    chat_id: 42,
                    reply_markup_message,
                },
            ));
        };
        let keyboard_button = |text: &str, r#type| tdlib::types::KeyboardButton {
            text: text.to_owned(),
            icon_custom_emoji_id: 0,
            style: tdlib::enums::ButtonStyle::Default,
            r#type,
        };
        let show_keyboard = |one_time| {
            tdlib::enums::ReplyMarkup::ShowKeyboard(tdlib::types::ReplyMarkupShowKeyboard {
                force_reply: false,
                rows: vec![vec![
                    keyboard_button("137", tdlib::enums::KeyboardButtonType::Text),
                    keyboard_button("Where", tdlib::enums::KeyboardButtonType::RequestLocation),
                ]],
                is_persistent: false,
                resize_keyboard: true,
                one_time,
                is_personal: false,
                input_field_placeholder: "Pick a number".to_owned(),
            })
        };
        let first_button = |bar: &ChatActionBar| {
            bar.imp()
                .reply_keyboard
                .first_child()
                .and_then(|row| row.first_child())
                .and_downcast::<gtk::Button>()
                .unwrap()
        };

        assert!(!imp.reply_keyboard_button.is_visible());
        set_markup(10, Some(show_keyboard(false)));
        assert!(imp.reply_keyboard_button.is_visible());
        assert!(imp.reply_keyboard_revealer.reveals_child());
        assert_eq!(
            imp.message_entry.placeholder_text().as_deref(),
            Some("Pick a number")
        );
        // A persistent keyboard stays after use.
        first_button(&bar).emit_clicked();
        assert!(imp.reply_keyboard_revealer.reveals_child());

        // A one-time keyboard hides after use, and stays hidden.
        set_markup(11, Some(show_keyboard(true)));
        first_button(&bar).emit_clicked();
        assert!(!imp.reply_keyboard_revealer.reveals_child());
        assert!(imp.reply_keyboard_button.is_visible(), "can be shown again");
        set_markup(11, Some(show_keyboard(true)));
        assert!(!imp.reply_keyboard_revealer.reveals_child());

        // A reply request starts a reply to its message, once.
        set_markup(
            12,
            Some(tdlib::enums::ReplyMarkup::ForceReply(
                tdlib::types::ReplyMarkupForceReply {
                    is_personal: false,
                    input_field_placeholder: String::new(),
                },
            )),
        );
        assert!(!imp.reply_keyboard_button.is_visible());
        assert_eq!(imp.state.get(), ChatActionBarState::Replying(12));
        bar.cancel_action();
        set_markup(
            12,
            Some(tdlib::enums::ReplyMarkup::ForceReply(
                tdlib::types::ReplyMarkupForceReply {
                    is_personal: false,
                    input_field_placeholder: String::new(),
                },
            )),
        );
        assert_eq!(imp.state.get(), ChatActionBarState::Composing);

        // Removing the keyboard restores the composer.
        set_markup(13, None);
        assert!(!imp.reply_keyboard_button.is_visible());
        assert!(!imp.reply_keyboard_revealer.reveals_child());
        assert_eq!(
            imp.message_entry.placeholder_text().as_deref(),
            Some(gettext("Message").as_str())
        );

        eprintln!("menu button of bots in the composer");
        let mut bot = user(1370);
        bot.r#type = tdlib::enums::UserType::Bot(tdlib::types::UserTypeBot {
            can_be_edited: false,
            can_join_groups: false,
            can_read_all_group_messages: false,
            has_main_web_app: false,
            has_topics: false,
            has_topic_sidebar: false,
            allows_users_to_create_topics: false,
            can_manage_bots: false,
            is_inline: false,
            inline_query_placeholder: String::new(),
            supports_guest_queries: false,
            is_guard: false,
            need_location: false,
            can_connect_to_business: false,
            can_be_added_to_attachment_menu: false,
            active_user_count: 0,
        });
        session.handle_update(tdlib::enums::Update::User(tdlib::types::UpdateUser {
            user: bot,
        }));
        let bot = session.try_user(1370).unwrap();
        let bot_chat = add_private_chat(&session, 1370, 1370, "Bot");

        // Only bots that have one show it
        assert!(!imp.bot_menu_button.is_visible());
        bar.set_property("chat", &bot_chat);
        assert!(!imp.bot_menu_button.is_visible());
        bot.set_bot_menu_button_for_test(Some(tdlib::types::BotMenuButton {
            text: "Order 137".to_owned(),
            url: "https://mini.app.test/menu".to_owned(),
        }));
        assert!(imp.bot_menu_button.is_visible());
        assert_eq!(imp.bot_menu_label.label(), "Order 137");
        bot.set_bot_menu_button_for_test(Some(tdlib::types::BotMenuButton {
            text: String::new(),
            url: "https://mini.app.test/menu".to_owned(),
        }));
        assert_eq!(imp.bot_menu_label.label(), gettext("Menu"));

        // Another chat hides it, and no longer follows the bot
        bar.set_property("chat", &without_draft);
        assert!(!imp.bot_menu_button.is_visible());
        bot.set_bot_menu_button_for_test(Some(tdlib::types::BotMenuButton {
            text: "Again".to_owned(),
            url: "https://mini.app.test/menu".to_owned(),
        }));
        assert!(!imp.bot_menu_button.is_visible());
        bar.set_property("chat", &bot_chat);
        assert!(imp.bot_menu_button.is_visible());
        bot.set_bot_menu_button_for_test(None);
        assert!(!imp.bot_menu_button.is_visible());

        eprintln!("commands menu of bots in the composer");
        let command = |command: &str, description: &str| tdlib::types::BotCommand {
            command: command.to_owned(),
            description: description.to_owned(),
            is_ephemeral: false,
        };
        let rows = |bar: &ChatActionBar| {
            let mut count = 0;
            while bar.imp().bot_commands_list.row_at_index(count).is_some() {
                count += 1;
            }
            count
        };
        assert!(!imp.bot_commands_button.is_visible(), "no commands");
        bot.set_bot_commands_for_test(vec![
            command("start", "Start the bot"),
            command("order", "Order 137 pizzas"),
        ]);
        assert!(imp.bot_commands_button.is_visible());
        assert_eq!(rows(&bar), 2);
        assert_eq!(imp.bot_commands.borrow()[1].1.command, "order");

        // The Mini App of the menu button takes the place of the commands
        bot.set_bot_menu_button_for_test(Some(tdlib::types::BotMenuButton {
            text: "Open".to_owned(),
            url: "https://mini.app.test/menu".to_owned(),
        }));
        assert!(imp.bot_menu_button.is_visible());
        assert!(!imp.bot_commands_button.is_visible());
        bot.set_bot_menu_button_for_test(None);
        assert!(imp.bot_commands_button.is_visible());

        // Another chat drops them
        bar.set_property("chat", &without_draft);
        assert!(!imp.bot_commands_button.is_visible());
        assert_eq!(rows(&bar), 0);
        bar.set_property("chat", &bot_chat);
        assert_eq!(rows(&bar), 2, "back in the chat of the bot");

        // The commands of a group carry their bots
        let group_commands = group_bot_commands(
            &session,
            vec![tdlib::types::BotCommands {
                bot_user_id: 1370,
                commands: vec![command("help", "")],
            }],
        );
        assert_eq!(group_commands.len(), 1);
        assert_eq!(group_commands[0].0, bot);
        bar.set_property("chat", &without_draft);
        bar.set_bot_commands(group_commands);
        assert!(imp.bot_commands_button.is_visible());
        assert_eq!(rows(&bar), 1);

        eprintln!("command suggestions while typing a slash");
        let type_text = |bar: &ChatActionBar, text: &str| {
            bar.imp()
                .message_entry
                .set_formatted_text(Some(model::BoxedFormattedText(formatted_text(text))));
        };
        let suggestions = |bar: &ChatActionBar| -> Vec<String> {
            let imp = bar.imp();
            if !imp.command_suggestions_revealer.reveals_child() {
                return Vec::new();
            }
            imp.suggested_commands
                .borrow()
                .iter()
                .map(|index| imp.bot_commands.borrow()[*index].1.command.clone())
                .collect()
        };
        type_text(&bar, "/he");
        assert_eq!(suggestions(&bar), ["help"]);
        type_text(&bar, "/help@pizza");
        assert_eq!(suggestions(&bar), ["help"]);
        type_text(&bar, "/x");
        assert!(suggestions(&bar).is_empty(), "nothing matches");
        type_text(&bar, "/help me");
        assert!(suggestions(&bar).is_empty(), "the command is complete");
        type_text(&bar, "");
        assert!(suggestions(&bar).is_empty());

        bar.set_property("chat", &bot_chat);
        type_text(&bar, "/");
        assert_eq!(suggestions(&bar), ["start", "order"]);
        type_text(&bar, "/OR");
        assert_eq!(suggestions(&bar), ["order"]);
        assert!(
            imp.command_suggestions_list.row_at_index(1).is_none(),
            "the list holds the suggestions only"
        );
        // New commands of the bot update the suggestions
        bot.set_bot_commands_for_test(vec![command("order", ""), command("orbit", "")]);
        assert_eq!(suggestions(&bar), ["order", "orbit"]);

        // Choosing one sends it in place of the typed text
        bar.activate_command_suggestion(1);
        assert!(imp
            .message_entry
            .formatted_text()
            .is_none_or(|text| text.0.text.is_empty()));
        assert!(suggestions(&bar).is_empty());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pasted_photo_type_has_an_extension() {
        // The clipboard is read for PHOTO_MIME_TYPES, so each of them has to
        // be handled: a JPEG used to hit unreachable!() ("image/jpg").
        for mime in PHOTO_MIME_TYPES {
            assert!(clipboard_image_extension(mime).is_some(), "{mime}");
        }
        assert_eq!(clipboard_image_extension("image/jpeg"), Some("jpg"));
        assert_eq!(clipboard_image_extension("image/gif"), None);
    }

    /// A picked file used to be unwrapped as a local UTF-8 path, which
    /// panicked on a remote file and on a file name that is not UTF-8.
    #[test]
    fn only_local_utf8_paths_are_sent() {
        use std::os::unix::ffi::OsStrExt;

        assert_eq!(
            local_utf8_path(&gio::File::for_path("/tmp/photo.png")).as_deref(),
            Some("/tmp/photo.png")
        );
        let not_utf8 = std::ffi::OsStr::from_bytes(b"/tmp/\xffphoto.png");
        assert_eq!(local_utf8_path(&gio::File::for_path(not_utf8)), None);
        assert_eq!(
            local_utf8_path(&gio::File::for_uri("https://example.org/photo.png")),
            None
        );
    }
}

#[cfg(test)]
mod command_tests {
    use super::command_matches;
    use super::command_prefix;
    use super::command_text;

    #[test]
    fn command_prefixes() {
        assert_eq!(command_prefix("/"), Some(""));
        assert_eq!(command_prefix("/ord"), Some("ord"));
        assert_eq!(command_prefix("/order_137"), Some("order_137"));
        assert_eq!(command_prefix("/start@pizza"), Some("start"));
        assert_eq!(command_prefix("/start "), None, "the command is complete");
        assert_eq!(command_prefix("/start now"), None);
        assert_eq!(command_prefix("hello /start"), None);
        assert_eq!(command_prefix(""), None);
        assert_eq!(command_prefix("/a@b@c"), None);
        assert_eq!(command_prefix("/путь"), None);
    }

    #[test]
    fn commands_match_their_beginnings() {
        assert!(command_matches("order", ""));
        assert!(command_matches("order", "Ord"));
        assert!(command_matches("order", "order"));
        assert!(!command_matches("order", "orders"));
        assert!(!command_matches("start", "ord"));
    }

    #[test]
    fn commands_name_their_bot_in_groups() {
        assert_eq!(command_text("start", None), "/start");
        assert_eq!(command_text("start", Some("pizza_bot")), "/start@pizza_bot");
        assert_eq!(
            command_text("start", Some("")),
            "/start",
            "a bot without a username"
        );
    }
}
