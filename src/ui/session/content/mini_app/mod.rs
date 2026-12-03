//! Mini Apps: web pages of bots, shown in a WebKit view.
//!
//! The page is a third party, so it is kept on a short leash:
//! - every bot has a WebKit session of its own, kept in the database
//!   directory of the account: bots see neither each other's data nor the
//!   data of the user's browser, and logging out removes it;
//! - before the first launch of a bot the user is told that the Mini App is
//!   not made by Telegram, unless Telegram vouches for the bot;
//! - the bridge only accepts the events of [`bridge`], from the main frame;
//! - the main frame stays on the origin TDLib gave; links elsewhere open in
//!   the browser after the user confirmed them, as do new windows;
//! - the page cannot download anything by itself, nor get any permission
//!   (camera, microphone, location, notifications, clipboard);
//! - the name of the bot and the close button are always visible, and the
//!   popups of the page carry the name of the bot.
//!
//! A Mini App opens in a dialog over the chat, and can be moved to a window
//! of its own, where the page goes on without reloading.

pub(crate) mod bridge;
pub(crate) mod shortcut;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Instant;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use serde_json::json;
use webkit::prelude::*;

use self::bridge::Event;
use self::bridge::Reply;
use super::bot_keyboard;
use super::telegram_link;
use super::ChatHistory;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::utils;

/// The name the application gives itself to TDLib.
const APPLICATION_NAME: &str = "paper_plane";
/// The name of the file whose presence says that the user accepted the
/// warning about the Mini Apps of a bot.
const ACCEPTED_FILE: &str = "accepted";

/// How a Mini App was opened.
#[derive(Debug, Clone)]
pub(crate) enum Launch {
    /// From an inline button of a message, or a link: the Mini App knows the
    /// chat, and is closed with `closeWebApp`.
    Chat(model::Chat),
    /// From a button of the reply keyboard: the Mini App may send data to the
    /// bot once, as the text of the button.
    Keyboard { button_text: String },
}

fn rgb(color: &gtk::gdk::RGBA) -> u32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    c(color.red()) << 16 | c(color.green()) << 8 | c(color.blue())
}

/// The colors of the application, for the page.
fn current_theme() -> bridge::Theme {
    let style_manager = adw::StyleManager::default();
    let dark = style_manager.is_dark();
    let accent = style_manager.accent_color();
    bridge::Theme::adwaita(
        dark,
        rgb(&accent.to_rgba()),
        rgb(&accent.to_standalone_rgba(dark)),
    )
}

fn open_parameters(theme: &bridge::Theme) -> tdlib::types::WebAppOpenParameters {
    tdlib::types::WebAppOpenParameters {
        theme: Some(theme.tdlib()),
        application_name: APPLICATION_NAME.to_owned(),
        mode: Some(tdlib::enums::WebAppOpenMode::FullSize),
    }
}

/// Asks the user whether to open the Mini Apps of a bot, the first time.
async fn accept_bot(parent: &impl IsA<gtk::Widget>, bot: &model::User) -> bool {
    let session = bot.session_();
    let dir = session.mini_app_dir(bot.id());
    if session.is_trusted_mini_app_bot(bot.id()) || dir.join(ACCEPTED_FILE).exists() {
        return true;
    }

    show_window_of(parent);
    let name = strings::user_display_name(bot, true);
    let dialog = adw::AlertDialog::builder()
        .heading(gettext_f("Open {bot}?", &[("bot", &name)]))
        .body(gettext(
            "This Mini App is made by a third party, not by Telegram. It will get your \
             name, username, language and the colors of the application, and can keep \
             data on this computer.",
        ))
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("open", &gettext("_Open"))]);
    dialog.set_default_response(Some("open"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);

    if dialog.choose_future(Some(parent)).await != "open" {
        return false;
    }
    if let Err(e) =
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(ACCEPTED_FILE), b""))
    {
        log::warn!("Could not remember the Mini Apps of bot {}: {e}", bot.id());
    }
    true
}

/// Opens the Mini App at `url` of `bot`, over the window of `parent`.
pub(crate) async fn open(
    parent: &impl IsA<gtk::Widget>,
    bot: &model::User,
    url: &str,
    launch: Launch,
) {
    if !accept_bot(parent, bot).await {
        return;
    }

    let session = bot.session_();
    let client_id = session.client_().id();
    let theme = current_theme();

    let result = match &launch {
        Launch::Chat(chat) => tdlib::functions::open_web_app(
            chat.id(),
            bot.id(),
            url.to_owned(),
            None,
            None,
            open_parameters(&theme),
            client_id,
        )
        .await
        .map(|tdlib::enums::WebAppInfo::WebAppInfo(info)| (Some(info.launch_id), info.url.url)),
        Launch::Keyboard { .. } => tdlib::functions::get_web_app_url(
            bot.id(),
            url.to_owned(),
            open_parameters(&theme),
            client_id,
        )
        .await
        .map(|tdlib::enums::WebAppUrl::WebAppUrl(url)| (None, url.url)),
    };

    show(parent.as_ref(), bot, launch, result, theme, false);
}

/// Shows the window of `widget`, which a link from outside the application
/// may have left hidden.
fn show_window_of(widget: &impl IsA<gtk::Widget>) {
    if let Some(window) = widget.root().and_downcast::<gtk::Window>() {
        if !window.is_visible() {
            window.present();
        }
    }
}

/// Shows the Mini App at the URL TDLib gave, over the window of `parent` or
/// in a window of its own.
fn show(
    parent: &gtk::Widget,
    bot: &model::User,
    launch: Launch,
    result: Result<(Option<i64>, String), tdlib::types::Error>,
    theme: bridge::Theme,
    detached: bool,
) {
    match result {
        Ok((launch_id, url)) => {
            let mini_app = MiniApp::new(parent, bot, launch, launch_id, &url, theme);
            mini_app.web_view().load_uri(&url);
            if detached {
                mini_app.present_in_window();
            } else {
                mini_app.present_in_dialog(parent);
            }
        }
        Err(e) => {
            log::warn!("Could not open the Mini App of bot {}: {e:?}", bot.id());
            show_window_of(parent);
            if parent.ancestor(adw::ToastOverlay::static_type()).is_some() {
                utils::show_toast(parent, gettext("Could not open the Mini App"));
            }
        }
    }
}

/// The private chat with `bot`.
async fn private_chat(bot: &model::User) -> Option<model::Chat> {
    let session = bot.session_();
    match tdlib::functions::create_private_chat(bot.id(), false, session.client_().id()).await {
        Ok(tdlib::enums::Chat::Chat(chat)) => session.try_chat(chat.id),
        Err(e) => {
            log::warn!("Error opening the chat of bot {}: {e:?}", bot.id());
            None
        }
    }
}

/// Opens the main Mini App of `bot`, as a link or a shortcut asks; a bot
/// without one opens the Mini App of its menu button.
pub(crate) async fn open_main(
    parent: &gtk::Widget,
    bot: &model::User,
    start_parameter: &str,
    detached: bool,
) {
    if !accept_bot(parent, bot).await {
        return;
    }
    let Some(chat) = private_chat(bot).await else {
        show(
            parent,
            bot,
            Launch::Keyboard {
                button_text: String::new(),
            },
            Err(not_found()),
            current_theme(),
            detached,
        );
        return;
    };
    let client_id = bot.session_().client_().id();
    let theme = current_theme();

    let has_main_web_app = matches!(
        &bot.user_type().0,
        tdlib::enums::UserType::Bot(info) if info.has_main_web_app
    );
    let result = if has_main_web_app {
        tdlib::functions::get_main_web_app(
            chat.id(),
            bot.id(),
            start_parameter.to_owned(),
            open_parameters(&theme),
            client_id,
        )
        .await
        .map(|tdlib::enums::MainWebApp::MainWebApp(app)| (None, app.url.url))
    } else {
        bot.load_full_info().await;
        match bot.bot_menu_button() {
            Some(menu_button) => tdlib::functions::open_web_app(
                chat.id(),
                bot.id(),
                menu_button.0.url,
                None,
                None,
                open_parameters(&theme),
                client_id,
            )
            .await
            .map(|tdlib::enums::WebAppInfo::WebAppInfo(info)| (Some(info.launch_id), info.url.url)),
            None => Err(not_found()),
        }
    };
    show(parent, bot, Launch::Chat(chat), result, theme, detached);
}

/// Opens the Mini App of `bot` called `short_name`, as a link asks.
pub(crate) async fn open_named(
    parent: &gtk::Widget,
    bot: &model::User,
    short_name: &str,
    start_parameter: &str,
    detached: bool,
) {
    if !accept_bot(parent, bot).await {
        return;
    }
    let client_id = bot.session_().client_().id();
    let found =
        match tdlib::functions::search_web_app(bot.id(), short_name.to_owned(), client_id).await {
            Ok(tdlib::enums::FoundWebApp::FoundWebApp(found)) => found,
            Err(e) => {
                show(
                    parent,
                    bot,
                    Launch::Keyboard {
                        button_text: String::new(),
                    },
                    Err(e),
                    current_theme(),
                    detached,
                );
                return;
            }
        };
    let allow_write_access = found.request_write_access && {
        let name = strings::user_display_name(bot, true);
        confirm_write_access(parent, &name).await
    };
    let Some(chat) = private_chat(bot).await else {
        show(
            parent,
            bot,
            Launch::Keyboard {
                button_text: String::new(),
            },
            Err(not_found()),
            current_theme(),
            detached,
        );
        return;
    };
    let theme = current_theme();
    let result = tdlib::functions::get_web_app_link_url(
        chat.id(),
        bot.id(),
        short_name.to_owned(),
        start_parameter.to_owned(),
        allow_write_access,
        open_parameters(&theme),
        client_id,
    )
    .await
    .map(|tdlib::enums::WebAppUrl::WebAppUrl(url)| (None, url.url));
    show(parent, bot, Launch::Chat(chat), result, theme, detached);
}

fn not_found() -> tdlib::types::Error {
    tdlib::types::Error {
        code: 404,
        message: "No Mini App".to_owned(),
    }
}

/// Asks whether the bot may send messages to the user.
async fn confirm_write_access(parent: &impl IsA<gtk::Widget>, bot_name: &str) -> bool {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext_f(
            "Allow {bot} to Message You?",
            &[("bot", bot_name)],
        ))
        .body(gettext("The bot will be able to send you messages."))
        .build();
    dialog.add_responses(&[
        ("cancel", &gettext("_Cancel")),
        ("accept", &gettext("_Allow")),
    ]);
    dialog.set_default_response(Some("accept"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("accept", adw::ResponseAppearance::Suggested);
    dialog.choose_future(Some(parent)).await == "accept"
}

/// What shows a Mini App.
#[derive(Debug, Clone)]
enum Host {
    /// A dialog over the window of the chat, at first.
    Dialog(adw::Dialog),
    /// A window of its own, once the user detached it.
    Window(adw::ApplicationWindow),
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MiniApp {
        pub(super) parent: glib::WeakRef<gtk::Widget>,
        /// The chat the Mini App was opened from, if any.
        pub(super) chat: RefCell<Option<model::Chat>>,
        pub(super) bot: OnceCell<model::User>,
        pub(super) launch: OnceCell<Launch>,
        pub(super) launch_id: Cell<Option<i64>>,
        /// The URL TDLib gave: the main frame stays on its origin.
        pub(super) origin: OnceCell<String>,
        pub(super) token: OnceCell<String>,
        pub(super) limiter: RefCell<bridge::RateLimiter>,
        pub(super) theme: Cell<Option<bridge::Theme>>,
        pub(super) theme_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) client_handler: RefCell<Option<(model::Client, glib::SignalHandlerId)>>,
        pub(super) host: RefCell<Option<Host>>,
        /// Whether the page asked to confirm closing it.
        pub(super) need_confirmation: Cell<bool>,
        /// Whether the window is closing without a confirmation.
        pub(super) closing: Cell<bool>,
        pub(super) shut_down: Cell<bool>,
        pub(super) popup_open: Cell<bool>,
        pub(super) data_sent: Cell<bool>,
        /// The URLs the user agreed to download.
        pub(super) allowed_downloads: RefCell<HashSet<String>>,

        pub(super) web_view: OnceCell<webkit::WebView>,
        pub(super) toast_overlay: adw::ToastOverlay,
        pub(super) back_button: gtk::Button,
        pub(super) settings_button: gtk::Button,
        pub(super) menu_button: gtk::MenuButton,
        pub(super) main_button: gtk::Button,
        pub(super) main_button_revealer: gtk::Revealer,
        pub(super) title: adw::WindowTitle,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MiniApp {
        const NAME: &'static str = "PaplMiniApp";
        type Type = super::MiniApp;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.install_action("mini-app.detach", None, |obj, _, _| obj.detach());
            klass.install_action("mini-app.add-shortcut", None, |obj, _, _| {
                obj.add_shortcut()
            });
        }
    }

    impl ObjectImpl for MiniApp {
        fn dispose(&self) {
            self.obj().shut_down();
        }
    }

    impl WidgetImpl for MiniApp {}
    impl BinImpl for MiniApp {}
}

glib::wrapper! {
    /// A Mini App of a bot, in a dialog over the window of the chat or in a
    /// window of its own.
    pub(crate) struct MiniApp(ObjectSubclass<imp::MiniApp>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MiniApp {
    fn new(
        parent: &gtk::Widget,
        bot: &model::User,
        launch: Launch,
        launch_id: Option<i64>,
        url: &str,
        theme: bridge::Theme,
    ) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.parent.set(Some(parent));
        let chat = match &launch {
            Launch::Chat(chat) => Some(chat.clone()),
            Launch::Keyboard { .. } => parent
                .ancestor(ChatHistory::static_type())
                .and_downcast::<ChatHistory>()
                .and_then(|history| history.chat()),
        };
        imp.chat.replace(chat);
        imp.bot.set(bot.clone()).unwrap();
        imp.launch.set(launch).unwrap();
        imp.launch_id.set(launch_id);
        imp.origin.set(url.to_owned()).unwrap();
        imp.token.set(bridge::new_token()).unwrap();
        imp.theme.set(Some(theme));

        obj.build_ui();

        // The Mini App goes with the session, when the user logs out
        let client = bot.session_().client_();
        let handler = client.connect_state_notify(clone!(
            #[weak]
            obj,
            move |client| {
                if !client
                    .state()
                    .is_some_and(|state| state.is::<model::ClientStateSession>())
                {
                    obj.force_close();
                }
            }
        ));
        imp.client_handler.replace(Some((client, handler)));
        obj
    }

    /// Shows the Mini App in a dialog over the window of `parent`.
    fn present_in_dialog(&self, parent: &gtk::Widget) {
        let dialog = adw::Dialog::builder()
            .title(self.bot_name())
            .content_width(420)
            .content_height(680)
            .can_close(!self.imp().need_confirmation.get())
            .child(self)
            .build();
        dialog.connect_close_attempt(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.confirm_close()
        ));
        dialog.connect_closed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |dialog| {
                // Not when the Mini App moved to a window
                if dialog.child().as_ref() == Some(obj.upcast_ref()) {
                    obj.shut_down();
                }
            }
        ));
        self.imp().host.replace(Some(Host::Dialog(dialog.clone())));
        self.action_set_enabled("mini-app.detach", true);
        dialog.present(Some(parent));
    }

    /// Whether the Mini App is in its dialog, and can move to a window.
    fn can_detach(&self) -> bool {
        matches!(&*self.imp().host.borrow(), Some(Host::Dialog(_)))
    }

    /// Moves the Mini App from its dialog to a window of its own. The page
    /// goes on: it is the same view, in another window.
    fn detach(&self) {
        let imp = self.imp();
        let Some(Host::Dialog(dialog)) = imp.host.borrow().clone() else {
            return;
        };
        let size = (self.width().max(420), self.height().max(680));
        dialog.set_child(gtk::Widget::NONE);
        self.present_in_window_of_size(size);
        dialog.force_close();
    }

    /// Shows the Mini App in a window of its own.
    fn present_in_window(&self) {
        self.present_in_window_of_size((420, 680));
    }

    fn present_in_window_of_size(&self, (width, height): (i32, i32)) {
        let imp = self.imp();
        let application = imp
            .parent
            .upgrade()
            .and_then(|parent| parent.root())
            .and_downcast::<gtk::Window>()
            .and_then(|window| window.application())
            .or_else(|| gio::Application::default().and_downcast::<gtk::Application>());

        let window = adw::ApplicationWindow::builder()
            .title(self.bot_name())
            .default_width(width)
            .default_height(height)
            .content(self)
            .build();
        window.set_application(application.as_ref());
        window.connect_close_request(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| obj.window_close_request()
        ));
        imp.host.replace(Some(Host::Window(window.clone())));
        self.action_set_enabled("mini-app.detach", false);
        window.present();
    }

    /// Adds the Mini App to the applications of the desktop, through the
    /// portal of the desktop.
    fn add_shortcut(&self) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match shortcut::install(obj.bot()).await {
                    Ok(true) => obj.show_toast(gettext("Added to the applications")),
                    Ok(false) => {}
                    Err(e) => {
                        log::warn!("Could not add a Mini App to the applications: {e}");
                        obj.show_toast(gettext("Could not add the Mini App to the applications"));
                    }
                }
            }
        ));
    }

    fn window_close_request(&self) -> glib::Propagation {
        let imp = self.imp();
        if imp.closing.get() || !imp.need_confirmation.get() {
            self.shut_down();
            glib::Propagation::Proceed
        } else {
            self.confirm_close();
            glib::Propagation::Stop
        }
    }

    /// Asks whether to close a page that asked for it.
    fn confirm_close(&self) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let dialog = adw::AlertDialog::builder()
                    .heading(gettext_f("Close {bot}?", &[("bot", &obj.bot_name())]))
                    .body(gettext("Changes that you made may not be saved."))
                    .build();
                dialog.add_responses(&[
                    ("cancel", &gettext("_Cancel")),
                    ("close", &gettext("_Close")),
                ]);
                dialog.set_close_response("cancel");
                dialog.set_response_appearance("close", adw::ResponseAppearance::Destructive);
                if dialog.choose_future(Some(&obj)).await == "close" {
                    obj.force_close();
                }
            }
        ));
    }

    fn set_need_confirmation(&self, need_confirmation: bool) {
        self.imp().need_confirmation.set(need_confirmation);
        if let Some(Host::Dialog(dialog)) = &*self.imp().host.borrow() {
            dialog.set_can_close(!need_confirmation);
        }
    }

    /// Closes the Mini App without asking.
    fn force_close(&self) {
        let host = self.imp().host.borrow().clone();
        match host {
            Some(Host::Dialog(dialog)) => {
                dialog.force_close();
            }
            Some(Host::Window(window)) => {
                // Not `close()`: with a dialog open, the window would only
                // close the dialog
                self.imp().closing.set(true);
                window.destroy();
                self.shut_down();
            }
            None => self.shut_down(),
        }
    }

    /// Ends the page, once the Mini App is closed.
    fn shut_down(&self) {
        let imp = self.imp();
        if imp.shut_down.replace(true) {
            return;
        }
        // The host holds the Mini App, which holds the host
        imp.host.take();
        if let Some(handler) = imp.theme_handler.take() {
            adw::StyleManager::default().disconnect(handler);
        }
        if let Some((client, handler)) = imp.client_handler.take() {
            client.disconnect(handler);
        }
        if let Some(web_view) = imp.web_view.get() {
            web_view.terminate_web_process();
        }
        if let Some(launch_id) = imp.launch_id.take() {
            let client_id = self.bot().session_().client_().id();
            utils::spawn(async move {
                if let Err(e) = tdlib::functions::close_web_app(launch_id, client_id).await {
                    log::warn!("Error closing a Mini App: {e:?}");
                }
            });
        }
    }

    fn bot(&self) -> &model::User {
        self.imp().bot.get().unwrap()
    }

    fn bot_name(&self) -> String {
        strings::user_display_name(self.bot(), true)
    }

    fn web_view(&self) -> &webkit::WebView {
        self.imp().web_view.get().unwrap()
    }

    fn build_ui(&self) {
        let imp = self.imp();
        let name = self.bot_name();

        imp.title.set_title(&name);
        imp.title.set_subtitle(&gettext("Mini App"));

        imp.back_button.set_icon_name("go-previous-symbolic");
        imp.back_button.set_tooltip_text(Some(&gettext("Back")));
        imp.back_button.set_visible(false);
        imp.back_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.send(&Reply::new("back_button_pressed", json!({})))
        ));

        imp.settings_button.set_icon_name("emblem-system-symbolic");
        imp.settings_button
            .set_tooltip_text(Some(&gettext("Settings")));
        imp.settings_button.set_visible(false);
        imp.settings_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.send(&Reply::new("settings_button_pressed", json!({})))
        ));

        let menu = gio::Menu::new();
        menu.append(Some(&gettext("Open in a _Window")), Some("mini-app.detach"));
        if shortcut::link(&self.bot().username()).is_some() {
            menu.append(
                Some(&gettext("_Add to Applications")),
                Some("mini-app.add-shortcut"),
            );
        }
        imp.menu_button.set_icon_name("view-more-symbolic");
        imp.menu_button.set_tooltip_text(Some(&gettext("Menu")));
        imp.menu_button.set_menu_model(Some(&menu));
        self.action_set_enabled("mini-app.detach", false);

        let header_bar = adw::HeaderBar::builder().title_widget(&imp.title).build();
        header_bar.pack_start(&imp.back_button);
        header_bar.pack_end(&imp.menu_button);
        header_bar.pack_end(&imp.settings_button);

        imp.main_button.add_css_class("suggested-action");
        imp.main_button.add_css_class("pill");
        imp.main_button.set_margin_top(6);
        imp.main_button.set_margin_bottom(6);
        imp.main_button.set_margin_start(12);
        imp.main_button.set_margin_end(12);
        imp.main_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.send(&Reply::new("main_button_pressed", json!({})))
        ));
        imp.main_button_revealer.set_child(Some(&imp.main_button));
        imp.main_button_revealer
            .set_transition_type(gtk::RevealerTransitionType::SlideUp);

        let web_view = self.create_web_view();
        imp.toast_overlay.set_child(Some(&web_view));
        imp.web_view.set(web_view).unwrap();

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header_bar);
        toolbar_view.set_content(Some(&imp.toast_overlay));
        toolbar_view.add_bottom_bar(&imp.main_button_revealer);
        self.set_child(Some(&toolbar_view));

        let handler = adw::StyleManager::default().connect_dark_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                let theme = current_theme();
                obj.imp().theme.set(Some(theme));
                obj.send(&theme.reply());
            }
        ));
        imp.theme_handler.replace(Some(handler));
    }

    fn create_web_view(&self) -> webkit::WebView {
        let imp = self.imp();
        let dir = self.bot().session_().mini_app_dir(self.bot().id());
        let data_dir = dir.join("data");
        let cache_dir = dir.join("cache");
        let network_session = webkit::NetworkSession::new(data_dir.to_str(), cache_dir.to_str());

        let content_manager = webkit::UserContentManager::new();
        content_manager.register_script_message_handler(bridge::HANDLER_NAME, None);
        content_manager.add_script(&webkit::UserScript::new(
            &bridge::injected_script(imp.token.get().unwrap()),
            webkit::UserContentInjectedFrames::TopFrame,
            webkit::UserScriptInjectionTime::Start,
            &[],
            &[],
        ));
        content_manager.connect_script_message_received(
            Some(bridge::HANDLER_NAME),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, value| obj.handle_message(&value.to_str())
            ),
        );

        let settings = webkit::Settings::new();
        settings.set_javascript_can_open_windows_automatically(false);
        settings.set_allow_file_access_from_file_urls(false);
        settings.set_enable_back_forward_navigation_gestures(false);
        settings.set_enable_developer_extras(cfg!(debug_assertions));

        let web_view = webkit::WebView::builder()
            .network_session(&network_session)
            .user_content_manager(&content_manager)
            .settings(&settings)
            .vexpand(true)
            .hexpand(true)
            .build();

        web_view.connect_permission_request(|_, request| {
            request.deny();
            true
        });
        web_view.connect_decide_policy(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            false,
            move |_, decision, kind| obj.decide_policy(decision, kind)
        ));
        web_view.connect_close(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.force_close();
            }
        ));
        web_view.connect_web_process_terminated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, reason| {
                log::warn!("The web process of a Mini App ended: {reason:?}");
                obj.force_close();
            }
        ));
        network_session.connect_download_started(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, download| obj.start_download(download)
        ));

        web_view
    }

    /// Keeps the main frame on the origin of the Mini App, and the page from
    /// opening windows and downloading files by itself.
    fn decide_policy(
        &self,
        decision: &webkit::PolicyDecision,
        kind: webkit::PolicyDecisionType,
    ) -> bool {
        use webkit::PolicyDecisionType::*;

        let origin = self.imp().origin.get().unwrap();
        match kind {
            NavigationAction | NewWindowAction => {
                let Some(uri) = decision
                    .downcast_ref::<webkit::NavigationPolicyDecision>()
                    .and_then(|d| d.navigation_action())
                    .and_then(|action| action.request())
                    .and_then(|request| request.uri())
                else {
                    decision.ignore();
                    return true;
                };
                let scheme = glib::Uri::peek_scheme(&uri).unwrap_or_default();
                let allowed = matches!(scheme.as_str(), "https" | "about" | "blob" | "data");
                if kind == NewWindowAction || !allowed {
                    decision.ignore();
                    self.offer_external(&uri);
                    return true;
                }
                false
            }
            Response => {
                let Some(response) = decision.downcast_ref::<webkit::ResponsePolicyDecision>()
                else {
                    return false;
                };
                let uri = response
                    .request()
                    .and_then(|request| request.uri())
                    .unwrap_or_default();
                if response.is_main_frame_main_resource() && !bridge::same_origin(origin, &uri) {
                    decision.ignore();
                    self.offer_external(&uri);
                    true
                } else if !response.is_mime_type_supported() {
                    // A download the page did not ask for through the bridge
                    decision.ignore();
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Offers to open a link of the page in the browser.
    fn offer_external(&self, uri: &str) {
        let scheme = glib::Uri::peek_scheme(uri).unwrap_or_default();
        if !matches!(scheme.as_str(), "http" | "https") {
            log::info!("A Mini App tried to open a {scheme} link");
            return;
        }
        let uri = uri.to_owned();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move { bot_keyboard::confirm_and_open_url(&obj, &uri).await }
        ));
    }

    /// Opens a link of Telegram the page gave, in the application.
    fn open_telegram_link(&self, link: String) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let session = obj.bot().session_();
                let detached = !obj.can_detach();
                telegram_link::open(obj.upcast_ref(), &session, &link, detached).await;
            }
        ));
    }

    fn start_download(&self, download: &webkit::Download) {
        let uri = download
            .request()
            .and_then(|request| request.uri())
            .unwrap_or_default();
        if !self
            .imp()
            .allowed_downloads
            .borrow_mut()
            .remove(uri.as_str())
        {
            log::info!("A Mini App tried to download a file by itself");
            download.cancel();
        }
    }

    fn send(&self, reply: &Reply) {
        self.web_view().evaluate_javascript(
            &reply.script(),
            None,
            None,
            gio::Cancellable::NONE,
            |result| {
                if let Err(e) = result {
                    log::debug!("Error sending an event to a Mini App: {e}");
                }
            },
        );
    }

    fn show_toast(&self, title: String) {
        self.imp()
            .toast_overlay
            .add_toast(adw::Toast::builder().title(title).timeout(3).build());
    }

    fn handle_message(&self, raw: &str) {
        let imp = self.imp();
        // The page of the main frame, which alone has the token, must be of
        // the origin of the Mini App.
        let on_origin = self
            .web_view()
            .uri()
            .is_some_and(|uri| bridge::same_origin(imp.origin.get().unwrap(), &uri));
        if !on_origin || !imp.limiter.borrow_mut().allow(Instant::now()) {
            return;
        }

        match bridge::parse(raw, imp.token.get().unwrap()) {
            Ok(event) => self.handle_event(event),
            Err(e) => log::info!("Mini App of bot {}: {e}", self.bot().id()),
        }
    }

    fn viewport(&self) -> Reply {
        let height = self.web_view().height();
        bridge::viewport_reply(if height > 0 { height } else { 680 })
    }

    fn handle_event(&self, event: Event) {
        let imp = self.imp();
        match event {
            Event::Ready => {
                if let Some(theme) = imp.theme.get() {
                    self.send(&theme.reply());
                }
                self.send(&self.viewport());
            }
            Event::Expand | Event::RequestViewport => self.send(&self.viewport()),
            Event::RequestTheme => {
                if let Some(theme) = imp.theme.get() {
                    self.send(&theme.reply());
                }
            }
            Event::Close => {
                self.force_close();
            }
            Event::SetupMainButton(button) => {
                imp.main_button.set_label(&button.text);
                imp.main_button
                    .set_sensitive(button.is_active && !button.is_progress_visible);
                imp.main_button_revealer
                    .set_reveal_child(button.is_visible && !button.text.is_empty());
            }
            Event::SetupBackButton { is_visible } => imp.back_button.set_visible(is_visible),
            Event::SetupSettingsButton { is_visible } => {
                imp.settings_button.set_visible(is_visible)
            }
            Event::SetupClosingBehavior { need_confirmation } => {
                self.set_need_confirmation(need_confirmation)
            }
            Event::OpenLink { url } if telegram_link::is_telegram_link(&url) => {
                self.open_telegram_link(url)
            }
            Event::OpenLink { url } => self.offer_external(&url),
            Event::OpenTgLink { path_full } => {
                self.open_telegram_link(format!("https://t.me{path_full}"))
            }
            Event::OpenPopup(popup) => self.open_popup(popup),
            Event::DataSend { data } => self.send_data(data),
            Event::SwitchInlineQuery { query, chat_types } => {
                self.switch_inline_query(&query, &chat_types)
            }
            Event::RequestWriteAccess => self.request_write_access(),
            Event::InvokeCustomMethod {
                req_id,
                method,
                params,
            } => self.invoke_custom_method(req_id, method, params),
            Event::RequestFileDownload { url, file_name } => self.download_file(url, file_name),
            Event::Refused(reply) => self.send(&reply),
            Event::Ignored => {}
        }
    }

    /// A popup of the page. It carries the name of the bot, so that it cannot
    /// pass for a dialog of the application.
    fn open_popup(&self, popup: bridge::Popup) {
        use bridge::PopupButtonKind::*;

        let imp = self.imp();
        if imp.popup_open.replace(true) {
            return;
        }

        let body = if popup.title.is_empty() {
            popup.message.clone()
        } else {
            format!("{}\n\n{}", popup.title, popup.message)
        };
        let dialog = adw::AlertDialog::builder()
            .heading(self.bot_name())
            .body(body)
            .build();
        for (i, button) in popup.buttons.iter().enumerate() {
            let id = format!("button-{i}");
            let label = match button.kind {
                Ok => gettext("_OK"),
                Close => gettext("_Close"),
                Cancel => gettext("_Cancel"),
                Default | Destructive => button.text.replace('_', "__"),
            };
            dialog.add_response(&id, &label);
            if button.kind == Destructive {
                dialog.set_response_appearance(&id, adw::ResponseAppearance::Destructive);
            }
        }
        // Not a button: the response of Escape and of a click outside
        dialog.set_close_response("dismiss");

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let response = dialog.choose_future(Some(&obj)).await;
                obj.imp().popup_open.set(false);
                let button_id = response
                    .strip_prefix("button-")
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| popup.buttons.get(i))
                    .map(|button| button.id.clone());
                obj.send(&Reply::new(
                    "popup_closed",
                    match button_id {
                        Some(id) => json!({ "button_id": id }),
                        None => json!({}),
                    },
                ));
            }
        ));
    }

    /// Asks a yes/no question about the bot.
    async fn confirm(&self, heading: String, body: String, accept: &str) -> bool {
        let dialog = adw::AlertDialog::builder()
            .heading(heading)
            .body(body)
            .build();
        dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("accept", accept)]);
        dialog.set_default_response(Some("accept"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("accept", adw::ResponseAppearance::Suggested);
        dialog.choose_future(Some(self)).await == "accept"
    }

    /// Sends the data of a keyboard Mini App to its bot, once, and closes.
    fn send_data(&self, data: String) {
        let imp = self.imp();
        let Some(Launch::Keyboard { button_text }) = imp.launch.get().cloned() else {
            log::info!("A Mini App that was not opened from a keyboard tried to send data");
            return;
        };
        if imp.data_sent.get() {
            return;
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let name = obj.bot_name();
                let accepted = obj
                    .confirm(
                        gettext_f("Send Data to {bot}?", &[("bot", &name)]),
                        gettext("The Mini App sends data to the bot in your name, then closes."),
                        &gettext("_Send"),
                    )
                    .await;
                if !accepted || obj.imp().data_sent.replace(true) {
                    return;
                }
                let bot = obj.bot();
                let client_id = bot.session_().client_().id();
                match tdlib::functions::send_web_app_data(bot.id(), button_text, data, client_id)
                    .await
                {
                    Ok(()) => {
                        obj.force_close();
                    }
                    Err(e) => {
                        obj.imp().data_sent.set(false);
                        log::warn!("Error sending the data of a Mini App: {e:?}");
                        obj.show_toast(gettext("Could not send the data"));
                    }
                }
            }
        ));
    }

    /// Puts `@bot query` into the composer of the chat the Mini App was
    /// opened from, where the user can still change it or not send it, and
    /// closes.
    fn switch_inline_query(&self, query: &str, chat_types: &[String]) {
        let imp = self.imp();
        let username = self.bot().username();
        let chat = imp.chat.borrow().clone();
        let (Some(chat), true, false) = (chat, chat_types.is_empty(), username.is_empty()) else {
            self.show_toast(gettext("Choosing a chat is not supported yet"));
            return;
        };

        // A window of its own leaves the user free to open another chat
        if matches!(&*imp.host.borrow(), Some(Host::Window(_))) {
            if let Some(application) = gio::Application::default() {
                let client_id = self.bot().session_().client_().id();
                application
                    .activate_action("select-chat", Some(&(client_id, chat.id()).to_variant()));
            }
        }

        let text = bot_keyboard::inline_query_text(&username, query);
        let history = imp
            .parent
            .upgrade()
            .and_then(|parent| parent.ancestor(ChatHistory::static_type()))
            .and_downcast::<ChatHistory>()
            .filter(|history| history.chat().as_ref() == Some(&chat));
        match history {
            Some(history)
                if history
                    .activate_action("chat-history.insert-text", Some(&text.to_variant()))
                    .is_ok() =>
            {
                self.force_close();
            }
            _ => self.show_toast(gettext("Could not open the chat")),
        }
    }

    fn request_write_access(&self) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let bot = obj.bot().clone();
                let client_id = bot.session_().client_().id();
                let allowed = if tdlib::functions::can_bot_send_messages(bot.id(), client_id)
                    .await
                    .is_ok()
                {
                    true
                } else {
                    let name = obj.bot_name();
                    obj.confirm(
                        gettext_f("Allow {bot} to Message You?", &[("bot", &name)]),
                        gettext("The bot will be able to send you messages."),
                        &gettext("_Allow"),
                    )
                    .await
                        && tdlib::functions::allow_bot_to_send_messages(bot.id(), client_id)
                            .await
                            .inspect_err(|e| log::warn!("Error allowing a bot to write: {e:?}"))
                            .is_ok()
                };
                obj.send(&Reply::new(
                    "write_access_requested",
                    json!({ "status": if allowed { "allowed" } else { "cancelled" } }),
                ));
            }
        ));
    }

    /// A method of the bot API that the bot itself answers (its cloud storage,
    /// for instance).
    fn invoke_custom_method(&self, req_id: String, method: String, params: String) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let bot = obj.bot();
                let client_id = bot.session_().client_().id();
                let data = match tdlib::functions::send_web_app_custom_request(
                    bot.id(),
                    method,
                    params,
                    client_id,
                )
                .await
                {
                    Ok(tdlib::enums::CustomRequestResult::CustomRequestResult(result)) => {
                        let result = serde_json::from_str::<serde_json::Value>(&result.result)
                            .unwrap_or(serde_json::Value::String(result.result));
                        json!({ "req_id": req_id, "result": result })
                    }
                    Err(e) => json!({ "req_id": req_id, "error": e.message }),
                };
                obj.send(&Reply::new("custom_method_invoked", data));
            }
        ));
    }

    /// A download the page asked for: TDLib checks it, the user picks where.
    fn download_file(&self, url: String, file_name: String) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let status = if obj.save_file(url, file_name).await {
                    "downloading"
                } else {
                    "cancelled"
                };
                obj.send(&Reply::new(
                    "file_download_requested",
                    json!({ "status": status }),
                ));
            }
        ));
    }

    async fn save_file(&self, url: String, file_name: String) -> bool {
        let bot = self.bot();
        let client_id = bot.session_().client_().id();
        if let Err(e) = tdlib::functions::check_web_app_file_download(
            bot.id(),
            file_name.clone(),
            url.clone(),
            client_id,
        )
        .await
        {
            log::info!("TDLib refused a download of a Mini App: {e:?}");
            return false;
        }

        // Only the base name: the page doesn't choose the directory
        let file_name = std::path::Path::new(&file_name)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file_dialog = gtk::FileDialog::builder()
            .title(gettext_f(
                "Save File of {bot}",
                &[("bot", &self.bot_name())],
            ))
            .initial_name(file_name)
            .modal(true)
            .build();
        let window = self.root().and_downcast::<gtk::Window>();
        let Ok(file) = file_dialog.save_future(window.as_ref()).await else {
            return false;
        };
        let Some(path) = file.path() else {
            return false;
        };

        self.imp()
            .allowed_downloads
            .borrow_mut()
            .insert(url.clone());
        let network_session = self.web_view().network_session().unwrap();
        let Some(download) = network_session.download_uri(&url) else {
            self.imp().allowed_downloads.borrow_mut().remove(&url);
            return false;
        };
        download.set_allow_overwrite(true);
        let destination = gio::File::for_path(&path).uri();
        download.connect_decide_destination(move |download, _| {
            download.set_destination(&destination);
            true
        });
        download.connect_finished(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.show_toast(gettext("File saved"))
        ));
        download.connect_failed(|_, e| log::warn!("Error downloading a file of a Mini App: {e}"));
        true
    }
}

/// Checks of the Mini App window that need GTK, see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    use std::time::Duration;

    use crate::model::test_support::*;

    eprintln!("mini app window and bridge");

    // The data of the Mini Apps goes to the data directory of the session
    let data_dir = temp_dir::TempDir::new().unwrap();
    let _ = crate::APPLICATION_OPTS.set(crate::ApplicationOptions {
        data_dir: data_dir.path().to_owned(),
        ..Default::default()
    });
    // A local page needs no network, and the build sandbox of Nix has no
    // user namespaces for the sandbox of WebKit.
    std::env::set_var("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS", "1");

    let context = glib::MainContext::new();
    context
        .with_thread_default(|| {
            let ctx = glib::MainContext::ref_thread_default();
            let iterate_until = |what: &str, done: &dyn Fn() -> bool| {
                let start = Instant::now();
                while !done() {
                    assert!(
                        start.elapsed() < Duration::from_secs(20),
                        "timed out: {what}"
                    );
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(5));
                }
            };

            let session = session();
            add_user(&session, 137);
            let bot = session.try_user(137).unwrap();

            // Bots that Telegram vouches for open without the warning
            let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
            assert!(!session.is_trusted_mini_app_bot(137));
            session.handle_update(tdlib::enums::Update::TrustedMiniAppBots(
                tdlib::types::UpdateTrustedMiniAppBots {
                    bot_user_ids: vec![137],
                },
            ));
            assert!(ctx.block_on(accept_bot(&parent, &bot)));
            assert!(session
                .mini_app_dir(137)
                .starts_with(data_dir.path().join("test")));

            let origin = "https://mini.app.test/app";
            let mini_app = MiniApp::new(
                parent.upcast_ref(),
                &bot,
                Launch::Keyboard {
                    button_text: "Open".to_owned(),
                },
                None,
                origin,
                current_theme(),
            );
            let imp = mini_app.imp();
            assert_eq!(imp.title.title(), strings::user_display_name(&bot, true));
            assert!(!imp.back_button.is_visible());
            assert!(!imp.settings_button.is_visible());
            assert!(!imp.main_button_revealer.reveals_child());

            // Every bot has a persistent WebKit session of its own
            let manager = mini_app
                .web_view()
                .network_session()
                .unwrap()
                .website_data_manager()
                .unwrap();
            assert!(!manager.is_ephemeral());
            assert_eq!(
                manager.base_data_directory().map(std::path::PathBuf::from),
                Some(session.mini_app_dir(137).join("data"))
            );

            // Events of the bridge
            mini_app.handle_event(Event::SetupBackButton { is_visible: true });
            assert!(imp.back_button.is_visible());
            mini_app.handle_event(Event::SetupClosingBehavior {
                need_confirmation: true,
            });
            assert!(imp.need_confirmation.get());
            mini_app.handle_event(Event::SetupClosingBehavior {
                need_confirmation: false,
            });
            assert!(!imp.need_confirmation.get());

            // An event without the token of the main frame changes nothing, even
            // from the right origin
            let forged = serde_json::to_string(&(
                "guess",
                "web_app_setup_settings_button",
                r#"{"is_visible":true}"#,
            ))
            .unwrap();
            mini_app.handle_message(&forged);
            assert!(!imp.settings_button.is_visible());

            // The page reaches the application through the injected proxy
            let window = gtk::Window::new();
            window.set_child(Some(&parent));
            window.present();
            mini_app.present_in_dialog(parent.upcast_ref());
            assert!(mini_app.can_detach());
            mini_app.web_view().load_html(
                r#"<!doctype html><script>
                window.TelegramWebviewProxy.postEvent("web_app_setup_main_button",
                    JSON.stringify({ is_visible: true, is_active: true, text: "Pay 137" }));
                window.TelegramWebviewProxy.postEvent("web_app_setup_settings_button",
                    JSON.stringify({ is_visible: true }));
            </script>"#,
                Some(origin),
            );
            iterate_until("the main button of the page", &|| {
                imp.main_button_revealer.reveals_child()
            });
            assert_eq!(imp.main_button.label().as_deref(), Some("Pay 137"));
            assert!(imp.main_button.is_sensitive());
            iterate_until("the settings button of the page", &|| {
                imp.settings_button.is_visible()
            });

            let run = |script: &str| {
                let value = std::rc::Rc::new(Cell::new(None));
                mini_app.web_view().evaluate_javascript(
                    script,
                    None,
                    None,
                    gio::Cancellable::NONE,
                    clone!(
                        #[strong]
                        value,
                        move |result| value.set(Some(result.map(|v| v.to_str().to_string()).ok()))
                    ),
                );
                iterate_until(script, &|| {
                    let result = value.take();
                    let done = result.is_some();
                    value.set(result);
                    done
                });
                value.take().unwrap()
            };

            // The proxy cannot be replaced by the page
            assert_eq!(
            run("window.TelegramWebviewProxy = null; typeof window.TelegramWebviewProxy.postEvent")
                .as_deref(),
            Some("function")
        );

            // Detached, the Mini App goes on in a window of its own, with the
            // same page
            run("window.kept = 137; 0");
            mini_app.handle_event(Event::SetupClosingBehavior {
                need_confirmation: true,
            });
            mini_app
                .activate_action("mini-app.detach", None)
                .expect("the menu detaches the Mini App");
            let Some(Host::Window(mini_app_window)) = imp.host.borrow().clone() else {
                panic!("the Mini App is not in a window");
            };
            assert!(!imp.shut_down.get());
            assert!(!mini_app.can_detach());
            assert_eq!(
                mini_app_window.title().as_deref(),
                Some(imp.title.title().as_str())
            );
            assert_eq!(
                mini_app.root().as_ref(),
                Some(mini_app_window.upcast_ref::<gtk::Root>())
            );
            iterate_until("the Mini App in its window", &|| mini_app.is_mapped());
            assert_eq!(run("String(window.kept)").as_deref(), Some("137"));
            mini_app.web_view().evaluate_javascript(
                r#"window.TelegramWebviewProxy.postEvent("web_app_setup_main_button",
                JSON.stringify({ is_visible: true, is_active: true, text: "Pay 137 again" }));"#,
                None,
                None,
                gio::Cancellable::NONE,
                |_| {},
            );
            iterate_until("the bridge in the window", &|| {
                imp.main_button.label().as_deref() == Some("Pay 137 again")
            });

            // The window asks before closing a page that wants it
            mini_app_window.close();
            assert!(mini_app_window.is_visible());
            assert!(!imp.shut_down.get());

            mini_app.handle_event(Event::Close);
            iterate_until("the end of the Mini App", &|| imp.shut_down.get());
            window.destroy();
        })
        .expect("a new main context can be acquired");
    // Not `isolated`, which frees its context: WebKit keeps the web process
    // of a destroyed view in its process cache, bound to the context it was
    // started on, and shuts it down when the default web context is
    // disposed at exit, which aborts once that context is gone.
    std::mem::forget(context);
}
