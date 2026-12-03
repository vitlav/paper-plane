use std::cell::OnceCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::config;
use crate::ui;
use crate::utils;

/// The values of the `forum-topics-position` setting, in the order of the
/// preferences row.
const FORUM_TOPICS_POSITIONS: [&str; 4] = ["auto", "left", "top", "hidden"];

/// The number of bytes in a megabyte.
const MIB: u64 = 1024 * 1024;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/preferences_dialog.ui")]
    pub(crate) struct PreferencesDialog {
        pub(super) session: OnceCell<ui::Session>,
        #[template_child]
        pub(super) run_in_background_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) follow_system_colors_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) dark_theme_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) forum_topics_position_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        pub(super) auto_download_media_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) auto_download_photos_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) auto_download_videos_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) auto_download_videos_max_size_spin: TemplateChild<adw::SpinRow>,
        #[template_child]
        pub(super) auto_download_files_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) auto_download_files_max_size_spin: TemplateChild<adw::SpinRow>,
        #[template_child]
        pub(super) cache_size_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) keep_deleted_messages_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) archive_retention_spin: TemplateChild<adw::SpinRow>,
        #[template_child]
        pub(super) archive_size_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PreferencesDialog {
        const NAME: &'static str = "PaplPreferencesDialog";
        type Type = super::PreferencesDialog;
        type ParentType = adw::PreferencesDialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action_async(
                "preferences.clear-cache",
                None,
                |widget, _, _| async move {
                    widget.clear_cache().await;
                },
            );
            klass.install_action_async(
                "preferences.clear-archive",
                None,
                |widget, _, _| async move {
                    widget.clear_archive().await;
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for PreferencesDialog {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<ui::Session>("session")
                    .construct_only()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "session" => self.session.set(value.get().unwrap()).unwrap(),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "session" => obj.session().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            // If the system supports color schemes, load the 'Follow system colors'
            // switch state, otherwise make that switch insensitive
            let style_manager = adw::StyleManager::default();
            if style_manager.system_supports_color_schemes() {
                let settings = gio::Settings::new(config::APP_ID);
                let follow_system_colors = settings.string("color-scheme") == "default";
                self.follow_system_colors_switch
                    .set_active(follow_system_colors);
            } else {
                self.follow_system_colors_switch.set_sensitive(false);
            }

            obj.setup_bindings();

            utils::spawn(clone!(
                #[weak]
                obj,
                async move {
                    obj.calculate_cache_size().await;
                    obj.calculate_archive_size().await;
                }
            ));
        }
    }

    impl WidgetImpl for PreferencesDialog {}
    impl AdwDialogImpl for PreferencesDialog {}
    impl PreferencesDialogImpl for PreferencesDialog {}
}

glib::wrapper! {
    pub(crate) struct PreferencesDialog(ObjectSubclass<imp::PreferencesDialog>)
        @extends gtk::Widget, adw::Dialog, adw::PreferencesDialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl From<&ui::Session> for PreferencesDialog {
    fn from(session: &ui::Session) -> Self {
        glib::Object::builder().property("session", session).build()
    }
}

impl PreferencesDialog {
    fn setup_bindings(&self) {
        let imp = self.imp();

        // 'Follow system colors' switch state handling
        imp.follow_system_colors_switch
            .connect_active_notify(|switch| {
                let style_manager = adw::StyleManager::default();
                let settings = gio::Settings::new(config::APP_ID);
                if switch.is_active() {
                    // Prefer light theme unless the system prefers dark colors
                    style_manager.set_color_scheme(adw::ColorScheme::PreferLight);
                    settings.set_string("color-scheme", "default").unwrap();
                } else {
                    // Set default state for the dark theme switch
                    style_manager.set_color_scheme(adw::ColorScheme::ForceLight);
                    settings.set_string("color-scheme", "light").unwrap();
                }
            });

        // 'Dark theme' switch state handling
        let follow_system_colors_switch = &*imp.follow_system_colors_switch;
        imp.dark_theme_switch.connect_active_notify(clone!(
            #[weak]
            follow_system_colors_switch,
            move |switch| {
                if !follow_system_colors_switch.is_active() {
                    let style_manager = adw::StyleManager::default();
                    let settings = gio::Settings::new(config::APP_ID);
                    if switch.is_active() {
                        // Dark mode
                        style_manager.set_color_scheme(adw::ColorScheme::ForceDark);
                        settings.set_string("color-scheme", "dark").unwrap();
                    } else {
                        // Light mode
                        style_manager.set_color_scheme(adw::ColorScheme::ForceLight);
                        settings.set_string("color-scheme", "light").unwrap();
                    }
                }
            }
        ));

        // Make the 'Dark theme' switch insensitive if the 'Follow system colors'
        // switch is active
        imp.follow_system_colors_switch
            .bind_property("active", &*imp.dark_theme_switch, "sensitive")
            .flags(glib::BindingFlags::SYNC_CREATE | glib::BindingFlags::INVERT_BOOLEAN)
            .build();

        // Have the 'Dark theme' switch state always updated with the dark state
        let style_manager = adw::StyleManager::default();
        style_manager
            .bind_property("dark", &*imp.dark_theme_switch, "active")
            .flags(glib::BindingFlags::SYNC_CREATE)
            .build();

        // 'Run in Background' switch state handling
        let settings = gio::Settings::new(config::APP_ID);
        settings
            .bind(
                "run-in-background",
                &*imp.run_in_background_switch,
                "active",
            )
            .build();

        // Where the topics of a forum are shown, in the order of the row.
        settings
            .bind(
                "forum-topics-position",
                &*imp.forum_topics_position_row,
                "selected",
            )
            .mapping(|variant, _| {
                let value = variant.get::<String>()?;
                let index = FORUM_TOPICS_POSITIONS
                    .iter()
                    .position(|position| *position == value)
                    .unwrap_or(0);
                Some((index as u32).to_value())
            })
            .set_mapping(|value, _| {
                let index = value.get::<u32>().ok()? as usize;
                FORUM_TOPICS_POSITIONS
                    .get(index)
                    .map(|position| position.to_variant())
            })
            .build();

        // Media download settings handling
        settings
            .bind(
                "auto-download-media",
                &*imp.auto_download_media_switch,
                "active",
            )
            .build();
        settings
            .bind(
                "auto-download-photos",
                &*imp.auto_download_photos_switch,
                "active",
            )
            .build();
        settings
            .bind(
                "auto-download-videos",
                &*imp.auto_download_videos_switch,
                "active",
            )
            .build();
        settings
            .bind(
                "auto-download-files",
                &*imp.auto_download_files_switch,
                "active",
            )
            .build();

        // The maximum sizes are stored in bytes but shown in megabytes.
        // The adjustments are created in code because this version of the
        // blueprint compiler cannot declare them inside templates.
        for (spin, default_mb) in [
            (&*imp.auto_download_videos_max_size_spin, 15.0),
            (&*imp.auto_download_files_max_size_spin, 3.0),
        ] {
            let adjustment = gtk::Adjustment::new(default_mb, 1.0, 2048.0, 1.0, 10.0, 0.0);
            spin.set_property("adjustment", &adjustment);
        }

        imp.auto_download_videos_max_size_spin
            .set_value(settings.uint("auto-download-videos-max-size") as f64 / MIB as f64);
        imp.auto_download_videos_max_size_spin.connect_notify_local(
            Some("value"),
            clone!(
                #[weak]
                settings,
                move |spin, _| {
                    settings
                        .set_uint(
                            "auto-download-videos-max-size",
                            (spin.value() * MIB as f64) as u32,
                        )
                        .unwrap();
                }
            ),
        );

        imp.auto_download_files_max_size_spin
            .set_value(settings.uint("auto-download-files-max-size") as f64 / MIB as f64);
        imp.auto_download_files_max_size_spin.connect_notify_local(
            Some("value"),
            clone!(
                #[weak]
                settings,
                move |spin, _| {
                    settings
                        .set_uint(
                            "auto-download-files-max-size",
                            (spin.value() * MIB as f64) as u32,
                        )
                        .unwrap();
                }
            ),
        );

        // The archive of deleted and edited messages
        settings
            .bind(
                "keep-deleted-messages",
                &*imp.keep_deleted_messages_switch,
                "active",
            )
            .build();
        imp.archive_retention_spin.set_property(
            "adjustment",
            gtk::Adjustment::new(90.0, 0.0, 3650.0, 1.0, 30.0, 0.0),
        );
        settings
            .bind(
                "message-archive-retention-days",
                &*imp.archive_retention_spin,
                "value",
            )
            .mapping(|variant, _| variant.get::<u32>().map(|days| f64::from(days).to_value()))
            .set_mapping(|value, _| {
                value
                    .get::<f64>()
                    .ok()
                    .map(|days| (days.round().clamp(0.0, 3650.0) as u32).to_variant())
            })
            .build();

        // Make the media rows insensitive when auto-downloading is disabled and
        // the maximum size rows also depend on their content type switches.
        {
            let media_switch = (*imp.auto_download_media_switch).clone();
            let photos_switch = (*imp.auto_download_photos_switch).clone();
            let videos_switch = (*imp.auto_download_videos_switch).clone();
            let files_switch = (*imp.auto_download_files_switch).clone();
            let videos_spin = (*imp.auto_download_videos_max_size_spin).clone();
            let files_spin = (*imp.auto_download_files_max_size_spin).clone();

            // The closure needs its own copies of the widgets because the
            // originals are used to connect and trigger it below.
            let update_media_sensitivity = {
                let media_switch = media_switch.clone();
                let photos_switch = photos_switch.clone();
                let videos_switch = videos_switch.clone();
                let files_switch = files_switch.clone();
                let videos_spin = videos_spin.clone();
                let files_spin = files_spin.clone();

                move |_: &gtk::Switch| {
                    let master = media_switch.is_active();

                    photos_switch.set_sensitive(master);
                    videos_switch.set_sensitive(master);
                    files_switch.set_sensitive(master);
                    videos_spin.set_sensitive(master && videos_switch.is_active());
                    files_spin.set_sensitive(master && files_switch.is_active());
                }
            };

            // Set the initial sensitivity of the media rows.
            update_media_sensitivity(&media_switch);

            media_switch.connect_active_notify(update_media_sensitivity.clone());
            videos_switch.connect_active_notify(update_media_sensitivity.clone());
            files_switch.connect_active_notify(update_media_sensitivity);
        }
    }

    async fn calculate_cache_size(&self) {
        let client_id = self.session().model().unwrap().client_().id();
        match tdlib::functions::get_storage_statistics(0, client_id).await {
            Ok(tdlib::enums::StorageStatistics::StorageStatistics(data)) => {
                let size = glib::format_size(data.size as u64);
                self.imp().cache_size_label.set_label(&size);
            }
            Err(e) => {
                log::warn!("Error getting the storage statistics: {e:?}");
            }
        }
    }

    async fn clear_cache(&self) {
        let client_id = self.session().model().unwrap().client_().id();
        match tdlib::functions::optimize_storage(
            0,
            0,
            0,
            0,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            false,
            0,
            client_id,
        )
        .await
        {
            Ok(tdlib::enums::StorageStatistics::StorageStatistics(data)) => {
                let size = glib::format_size(data.size as u64);
                self.imp().cache_size_label.set_label(&size);

                self.add_toast(adw::Toast::new(&gettext("Cache cleared")));
            }
            Err(e) => {
                log::warn!("Error optimizing the storage: {e:?}");
            }
        }
    }

    fn message_archive(&self) -> Option<crate::model::MessageArchive> {
        Some(self.session().model()?.message_archive())
    }

    async fn calculate_archive_size(&self) {
        let Some(archive) = self.message_archive() else {
            return;
        };
        let statistics = archive.statistics().await;
        self.imp()
            .archive_size_label
            .set_label(&archive_size_text(statistics));
    }

    /// Removes everything the archive kept, after a confirmation: it cannot
    /// be undone.
    async fn clear_archive(&self) {
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Remove Kept Messages?"))
            .body(gettext(
                "The copies of deleted messages and the earlier versions of edited messages will be removed. This cannot be undone.",
            ))
            .build();
        dialog.add_responses(&[
            ("cancel", &gettext("_Cancel")),
            ("remove", &gettext("_Remove")),
        ]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);

        if dialog.choose_future(Some(self)).await != "remove" {
            return;
        }

        let Some(archive) = self.message_archive() else {
            return;
        };
        archive.clear().await;
        self.calculate_archive_size().await;
        self.add_toast(adw::Toast::new(&gettext("Kept messages removed")));
    }

    pub(crate) fn session(&self) -> &ui::Session {
        self.imp().session.get().unwrap()
    }
}

/// "N messages, M deleted · size" for the size of the message archive.
fn archive_size_text(statistics: crate::model::ArchiveStatistics) -> String {
    utils::freplace(
        gettext("{messages} messages, {deleted} deleted · {size}"),
        &[
            ("messages", &statistics.messages.to_string()),
            ("deleted", &statistics.deleted_messages.to_string()),
            ("size", &glib::format_size(statistics.size)),
        ],
    )
}
