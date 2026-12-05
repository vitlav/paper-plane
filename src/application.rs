use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::AdwDialogExt;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::config;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct Application {
        pub(super) window: OnceCell<glib::WeakRef<ui::Window>>,
        pub(super) background_hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Application {
        const NAME: &'static str = "PaplApplication";
        type Type = super::Application;
        type ParentType = adw::Application;
    }

    impl ObjectImpl for Application {}

    impl ApplicationImpl for Application {
        fn activate(&self) {
            log::debug!("GtkApplication<Application>::activate");

            let obj = self.obj();
            obj.ensure_main_window();
            obj.present_main_window();
        }

        /// Links of Telegram given to the application: `paper-plane tg://…`,
        /// from the browser or from the shortcut of a Mini App.
        fn open(&self, files: &[gio::File], _hint: &str) {
            log::debug!("GtkApplication<Application>::open");

            let obj = self.obj();
            obj.ensure_main_window();
            for file in files {
                obj.open_link(ui::telegram_link::from_command_line(file));
            }
        }

        fn startup(&self) {
            log::debug!("GtkApplication<Application>::startup");

            log::info!("Paper Plane ({})", config::APP_ID);
            log::info!("Version: {} ({})", config::VERSION, config::PROFILE);
            log::info!("Datadir: {}", config::PKGDATADIR);

            self.parent_startup();

            let obj = self.obj();

            // Set icons for shell
            gtk::Window::set_default_icon_name(config::APP_ID);

            obj.setup_gactions();
            obj.setup_automation();
            obj.setup_accels();
            obj.load_color_scheme();
        }
    }

    impl GtkApplicationImpl for Application {}
    impl AdwApplicationImpl for Application {}
}

glib::wrapper! {
    pub(crate) struct Application(ObjectSubclass<imp::Application>)
        @extends gio::Application, gtk::Application, adw::Application,
        @implements gio::ActionMap, gio::ActionGroup;
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

impl Application {
    pub(crate) fn new() -> Self {
        glib::Object::builder()
            .property("application-id", config::APP_ID)
            .property("resource-base-path", "/app/drey/paper-plane/")
            .property("flags", gio::ApplicationFlags::HANDLES_OPEN)
            .build()
    }

    /// Creates the main window, without showing it.
    fn ensure_main_window(&self) {
        let imp = self.imp();
        if imp.window.get().is_none() {
            let window = ui::Window::new(self);
            imp.window
                .set(window.downgrade())
                .expect("Window already set.");
        }
    }

    /// Opens a link of Telegram in the active session, once the user is
    /// logged in. Chats show the main window; Mini Apps open in a window of
    /// their own.
    fn open_link(&self, link: String) {
        // The application stays while the session gets ready
        let hold = self.hold();
        utils::spawn(clone!(
            #[weak(rename_to = app)]
            self,
            async move {
                let _hold = hold;
                let Some(session) = app.ready_session().await else {
                    log::info!("No session to open {link}");
                    app.present_main_window();
                    return;
                };
                let model = session.model().unwrap();
                ui::telegram_link::open(session.upcast_ref(), &model, &link, true).await;
            }
        ));
    }

    /// The view of the active session, waiting for it while the application
    /// starts. None when nobody is logged in.
    async fn ready_session(&self) -> Option<ui::Session> {
        const STEP: std::time::Duration = std::time::Duration::from_millis(200);
        const STEPS: u32 = 150;

        for _ in 0..STEPS {
            let view = self.main_window().client_manager_view().clone();
            if let Some(session) = view.session() {
                return Some(session);
            }
            let logging_in = view
                .active_client()
                .and_then(|client| client.state())
                .is_some_and(|state| state.is::<crate::model::ClientStateAuth>());
            if logging_in {
                return None;
            }
            glib::timeout_future(STEP).await;
        }
        None
    }

    fn main_window(&self) -> ui::Window {
        self.imp().window.get().unwrap().upgrade().unwrap()
    }

    /// Presents the main window, releasing the background hold if the app was
    /// running in the background.
    pub(crate) fn present_main_window(&self) {
        self.leave_background();
        log::debug!("Presenting main window");

        let window = self.main_window();

        // Re-open the chat that was viewed before entering the background.
        window.client_manager_view().set_chats_open(true);

        window.present();
    }

    /// Keeps the app alive in the background while no window is visible, so
    /// that notifications can still be received.
    pub(crate) fn enter_background(&self) {
        let mut hold = self.imp().background_hold.borrow_mut();

        if hold.is_none() {
            *hold = Some(self.hold());
        }
    }

    /// Releases the hold of [`Self::enter_background`], if any.
    fn leave_background(&self) {
        self.imp().background_hold.take();
    }

    fn setup_gactions(&self) {
        // Quit
        let action_quit = gio::SimpleAction::new("quit", None);
        action_quit.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                // Save the window state without going through the close
                // request, which would keep the app running in the background
                // instead of quitting.
                if let Err(err) = app.main_window().save_window_size() {
                    log::warn!("Failed to save window state, {}", err);
                }
                // Let TDLib save its state and stop before the process exits
                app.main_window()
                    .client_manager_view()
                    .client_manager()
                    .close_all();
                app.quit();
            }
        ));
        self.add_action(&action_quit);

        // About
        let action_about = gio::SimpleAction::new("about", None);
        action_about.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.show_about_dialog();
            }
        ));
        self.add_action(&action_about);

        // Select chat
        let action_select_chat =
            gio::SimpleAction::new("select-chat", Some(glib::VariantTy::new("(ix)").unwrap()));
        action_select_chat.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, data| {
                // The window may still be hidden while running in the
                // background, e.g. when the user activated a notification.
                app.present_main_window();

                let (client_id, chat_id) = data.unwrap().get().unwrap();
                app.main_window().select_chat(client_id, chat_id);
            }
        ));
        self.add_action(&action_select_chat);

        // Mark chat as read, from a notification button. The window is not
        // shown, the app may keep running in the background.
        let action_mark_chat_read = gio::SimpleAction::new(
            "mark-chat-read",
            Some(glib::VariantTy::new("(ixx)").unwrap()),
        );
        action_mark_chat_read.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, data| {
                let (client_id, chat_id, message_id) = data.unwrap().get().unwrap();
                app.main_window()
                    .mark_chat_read(client_id, chat_id, message_id);
            }
        ));
        self.add_action(&action_mark_chat_read);

        // New login on production server
        let action_new_login_production_server =
            gio::SimpleAction::new("new-login-production-server", None);
        action_new_login_production_server.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.main_window()
                    .client_manager_view()
                    .add_new_client(false);
            }
        ));
        self.add_action(&action_new_login_production_server);

        // New login on test server
        let action_new_login_test_server = gio::SimpleAction::new("new-login-test-server", None);
        action_new_login_test_server.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.main_window().client_manager_view().add_new_client(true);
            }
        ));
        self.add_action(&action_new_login_test_server);
    }

    // Sets up keyboard shortcuts
    fn setup_accels(&self) {
        self.set_accels_for_action("app.quit", &["<primary>q"]);
    }

    fn load_color_scheme(&self) {
        let style_manager = adw::StyleManager::default();
        let settings = gio::Settings::new(config::APP_ID);
        match settings.string("color-scheme").as_ref() {
            "light" => style_manager.set_color_scheme(adw::ColorScheme::ForceLight),
            "dark" => style_manager.set_color_scheme(adw::ColorScheme::ForceDark),
            _ => style_manager.set_color_scheme(adw::ColorScheme::PreferLight),
        }
    }

    fn show_about_dialog(&self) {
        let about = adw::AboutDialog::builder()
            .application_name("Paper Plane")
            .application_icon(config::APP_ID)
            .version(config::VERSION)
            .website("https://github.com/vitlav/paper-plane")
            .issue_url("https://github.com/vitlav/paper-plane/issues")
            .support_url("https://t.me/paperplanechat")
            .developer_name(gettext("Paper Plane developers"))
            .copyright("© 2021–2023 Marco Melorio")
            .license_type(gtk::License::Gpl30)
            .developers([
                "Karol Lademan https://github.com/karl0d",
                "Marco Melorio (orig. author) https://github.com/melix99",
                "Marcus Behrendt https://github.com/marhkb",
                "Yuri Izmer https://github.com/yuraiz",
            ])
            .designers([
                "Marco Melorio https://github.com/melix99",
                "Yuri Izmer https://github.com/yuraiz",
            ])
            .artists([
                "Mateus Santos https://github.com/swyknox",
                "noëlle https://github.com/jannuary",
            ])
            .build();

        about.add_acknowledgement_section(
            Some(&gettext("Sponsors")),
            &["Alisson Lauffer", "Jordan Maris"],
        );
        about.add_legal_section(
            "Maps",
            Some(&gettext(
                "<span size=\"small\">Map data by \
                <a href=\"https://www.openstreetmap.org\">OpenStreetMap</a> \
                and contributors</span>",
            )),
            gtk::License::Custom,
            Some(&gettext(
                "OpenStreetMap® is open data, licensed under the \
                <a href=\"https://opendatacommons.org/licenses/odbl\">\
                Open Data Commons Open Database License </a> (ODbL) by the \
                <a href=\"https://osmfoundation.org\">OpenStreetMap Foundation</a> (OSMF).",
            )),
        );

        about.present(Some(&self.main_window()));
    }
}

/// Checks of the background mode that need GTK, see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    eprintln!("running in the background");

    let app = Application::new();
    assert!(app.imp().background_hold.borrow().is_none());

    // Entering the background holds the application once, however often
    // the window is hidden.
    app.enter_background();
    app.enter_background();
    assert!(app.imp().background_hold.borrow().is_some());

    // Presenting the window (present_main_window) releases the hold, once
    // however often it is presented, and the background can be entered again.
    app.leave_background();
    assert!(app.imp().background_hold.borrow().is_none());
    app.leave_background();
    assert!(app.imp().background_hold.borrow().is_none());
    app.enter_background();
    assert!(app.imp().background_hold.borrow().is_some());
    app.leave_background();
}
