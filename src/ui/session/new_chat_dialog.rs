//! The dialog that creates a new group or channel.
//!
//! A group starts with choosing its members among the contacts (which may be
//! none), then its name; a channel only asks for its name and description.
//! The new chat is opened by the session (`chat-created`).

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
use gtk::CompositeTemplate;

use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::types::ChatId;
use crate::types::UserId;
use crate::ui;
use crate::utils;

/// What the dialog creates.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NewChatKind {
    #[default]
    Group,
    Channel,
}

/// Whether TDLib accepts `title` as the title of a new chat: 1 to 128
/// characters, not only spaces.
pub(crate) fn is_valid_title(title: &str) -> bool {
    let title = title.trim();
    !title.is_empty() && title.chars().count() <= 128
}

/// Whether TDLib accepts `description` as the description of a new channel.
pub(crate) fn is_valid_description(description: &str) -> bool {
    description.trim().chars().count() <= 255
}

/// Whether `user` is shown for the search `query` (by its name or username).
fn matches_query(user: &model::User, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    strings::user_display_name(user, true)
        .to_lowercase()
        .contains(&query)
        || user.username().to_lowercase().contains(&query)
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/new_chat_dialog.ui")]
    pub(crate) struct NewChatDialog {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) kind: Cell<NewChatKind>,
        /// The contacts, sorted by their name.
        pub(super) contacts: OnceCell<gio::ListStore>,
        pub(super) filter: OnceCell<gtk::CustomFilter>,
        pub(super) filtered: OnceCell<gtk::FilterListModel>,
        /// The chosen members, in the order they were chosen.
        pub(super) selected: RefCell<Vec<UserId>>,
        pub(super) contacts_loaded: Cell<bool>,
        pub(super) creating: Cell<bool>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub(super) members_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(super) search_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub(super) members_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) members_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub(super) details_page: TemplateChild<adw::NavigationPage>,
        #[template_child]
        pub(super) details_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub(super) title_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub(super) description_row: TemplateChild<adw::EntryRow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NewChatDialog {
        const NAME: &'static str = "PaplNewChatDialog";
        type Type = super::NewChatDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();

            klass.install_action("new-chat.next", None, |widget, _, _| {
                widget.imp().navigation_view.push_by_tag("details");
            });
            klass.install_action_async("new-chat.create", None, |widget, _, _| async move {
                widget.create().await;
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[gtk::template_callbacks]
    impl NewChatDialog {
        #[template_callback]
        pub(super) fn on_search_changed(&self) {
            if let Some(filter) = self.filter.get() {
                filter.changed(gtk::FilterChange::Different);
            }
        }

        #[template_callback]
        fn on_details_changed(&self) {
            self.obj().update_create_action();
        }

        /// Enter in the name creates the chat, as the button does.
        #[template_callback]
        fn on_title_activated(&self) {
            let obj = self.obj();
            if obj.can_create() {
                let _ = obj.activate_action("new-chat.create", None);
            }
        }
    }

    impl ObjectImpl for NewChatDialog {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("chat-created")
                    .param_types([i64::static_type()])
                    .build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj().clone();
            let contacts = gio::ListStore::new::<model::User>();
            let filter = gtk::CustomFilter::new(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                true,
                move |item| {
                    item.downcast_ref::<model::User>()
                        .is_some_and(|user| matches_query(user, &obj.imp().search_entry.text()))
                }
            ));
            let filtered = gtk::FilterListModel::new(Some(contacts.clone()), Some(filter.clone()));
            filtered.connect_items_changed(clone!(
                #[weak]
                obj,
                move |_, _, _, _| obj.update_members_stack()
            ));

            self.members_list.bind_model(
                Some(&filtered),
                clone!(
                    #[weak]
                    obj,
                    #[upgrade_or_else]
                    || gtk::ListBoxRow::new().upcast(),
                    move |item| obj.member_row(item.downcast_ref().unwrap()).upcast()
                ),
            );

            self.contacts.set(contacts).unwrap();
            self.filter.set(filter).unwrap();
            self.filtered.set(filtered).unwrap();

            obj.update_create_action();
        }
    }

    impl WidgetImpl for NewChatDialog {}
    impl AdwDialogImpl for NewChatDialog {}
}

glib::wrapper! {
    pub(crate) struct NewChatDialog(ObjectSubclass<imp::NewChatDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl NewChatDialog {
    /// A dialog that creates a chat of `kind` in `session`. The contacts of
    /// a group are fetched in the background.
    pub(crate) fn new(session: &model::ClientStateSession, kind: NewChatKind) -> Self {
        let obj = Self::with_kind(session, kind);

        if kind == NewChatKind::Group {
            utils::spawn(clone!(
                #[weak]
                obj,
                #[weak]
                session,
                async move {
                    match session.fetch_contacts().await {
                        Ok(users) => obj.set_contacts(users),
                        Err(e) => {
                            log::warn!("Failed to fetch the contacts: {e:?}");
                            obj.set_contacts(Vec::new());
                        }
                    }
                }
            ));
        }

        obj
    }

    /// The dialog without fetching the contacts.
    fn with_kind(session: &model::ClientStateSession, kind: NewChatKind) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.session.set(Some(session));
        imp.kind.set(kind);

        match kind {
            NewChatKind::Group => {
                obj.set_title(&gettext("New Group"));
                imp.details_page.set_title(&gettext("New Group"));
                imp.title_row.set_title(&gettext("Group Name"));
                obj.set_property("focus-widget", &*imp.search_entry);
                obj.update_members_title();
            }
            NewChatKind::Channel => {
                obj.set_title(&gettext("New Channel"));
                imp.details_page.set_title(&gettext("New Channel"));
                imp.title_row.set_title(&gettext("Channel Name"));
                imp.description_row.set_visible(true);
                imp.navigation_view.replace_with_tags(&["details"]);
                obj.set_property("focus-widget", &*imp.title_row);
            }
        }

        obj
    }

    pub(crate) fn kind(&self) -> NewChatKind {
        self.imp().kind.get()
    }

    /// The tag of the visible page: `members` or `details`.
    pub(crate) fn page(&self) -> Option<glib::GString> {
        self.imp()
            .navigation_view
            .visible_page()
            .and_then(|page| page.tag())
    }

    /// Whether the contacts to choose the members from are loaded.
    pub(crate) fn contacts_loaded(&self) -> bool {
        self.imp().contacts_loaded.get()
    }

    /// The chosen members, in the order they were chosen.
    pub(crate) fn selected_members(&self) -> Vec<UserId> {
        self.imp().selected.borrow().clone()
    }

    /// Shows `users` (sorted by their name) to choose the members from.
    pub(crate) fn set_contacts(&self, mut users: Vec<model::User>) {
        let imp = self.imp();
        users.sort_by_cached_key(|user| strings::user_display_name(user, true).to_lowercase());
        let contacts = imp.contacts.get().unwrap();
        imp.contacts_loaded.set(true);
        contacts.splice(0, contacts.n_items(), &users);
        // Without contacts no items changed, which updates the stack.
        self.update_members_stack();
    }

    /// Toggles `user_id` as a member, as clicking its row does. Returns
    /// `false` if the contact is not shown.
    pub(crate) fn toggle_member(&self, user_id: UserId) -> bool {
        let imp = self.imp();
        let Some(filtered) = imp.filtered.get() else {
            return false;
        };
        let position = (0..filtered.n_items()).find(|i| {
            filtered
                .item(*i)
                .and_downcast::<model::User>()
                .is_some_and(|user| user.id() == user_id)
        });
        match position.and_then(|i| imp.members_list.row_at_index(i as i32)) {
            Some(row) => row.downcast::<adw::ActionRow>().is_ok_and(|row| {
                adw::prelude::ActionRowExt::activate(&row);
                true
            }),
            None => false,
        }
    }

    /// Fills in the name and the description, as typing them does.
    pub(crate) fn set_details(&self, title: &str, description: &str) {
        let imp = self.imp();
        imp.title_row.set_text(title);
        imp.description_row.set_text(description);
    }

    /// The row of a contact, checked when it is a chosen member.
    fn member_row(&self, user: &model::User) -> adw::ActionRow {
        let avatar: ui::Avatar = glib::Object::builder()
            .property("size", 32)
            .property("item", user)
            .build();
        let check = gtk::CheckButton::builder()
            .valign(gtk::Align::Center)
            .active(self.imp().selected.borrow().contains(&user.id()))
            .build();
        let row = adw::ActionRow::builder()
            .title(strings::user_display_name(user, true))
            .subtitle(strings::user_status(&user.status().0))
            .use_markup(false)
            .activatable_widget(&check)
            .build();
        row.add_prefix(&avatar);
        row.add_suffix(&check);

        let user_id = user.id();
        check.connect_toggled(clone!(
            #[weak(rename_to = obj)]
            self,
            move |check| obj.set_member(user_id, check.is_active())
        ));

        row
    }

    fn set_member(&self, user_id: UserId, member: bool) {
        {
            let mut selected = self.imp().selected.borrow_mut();
            let position = selected.iter().position(|id| *id == user_id);
            match (member, position) {
                (true, None) => selected.push(user_id),
                (false, Some(position)) => {
                    selected.remove(position);
                }
                _ => return,
            }
        }
        self.update_members_title();
    }

    fn update_members_title(&self) {
        let imp = self.imp();
        let count = imp.selected.borrow().len();
        let subtitle = if count == 0 {
            String::new()
        } else {
            ngettext_f(
                "{count} member",
                "{count} members",
                count as u32,
                &[("count", &count.to_string())],
            )
        };
        imp.members_title.set_subtitle(&subtitle);
        imp.details_group.set_description(if subtitle.is_empty() {
            None
        } else {
            Some(&subtitle)
        });
    }

    fn update_members_stack(&self) {
        let imp = self.imp();
        let loaded = imp.contacts_loaded.get();
        let empty = imp.filtered.get().is_none_or(|model| model.n_items() == 0);
        let page = match (loaded, empty) {
            (false, _) => "loading",
            (true, true) => "empty",
            (true, false) => "list",
        };
        imp.members_stack.set_visible_child_name(page);
    }

    /// Whether the details are complete and nothing is being created.
    fn can_create(&self) -> bool {
        let imp = self.imp();
        !imp.creating.get()
            && is_valid_title(&imp.title_row.text())
            && is_valid_description(&imp.description_row.text())
    }

    fn update_create_action(&self) {
        self.action_set_enabled("new-chat.create", self.can_create());
    }

    fn set_creating(&self, creating: bool) {
        let imp = self.imp();
        imp.creating.set(creating);
        imp.navigation_view.set_sensitive(!creating);
        self.set_can_close(!creating);
        self.update_create_action();
    }

    async fn create(&self) {
        let imp = self.imp();
        if !self.can_create() {
            return;
        }
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let title = imp.title_row.text().trim().to_owned();

        self.set_creating(true);
        let result = match self.kind() {
            NewChatKind::Group => session.create_group(title, self.selected_members()).await,
            NewChatKind::Channel => session
                .create_channel(title, imp.description_row.text().trim().to_owned())
                .await
                .map(|chat_id| (chat_id, Vec::new())),
        };
        self.set_creating(false);

        match result {
            Ok((chat_id, failed)) => self.created(&session, chat_id, &failed),
            Err(e) => {
                log::warn!("Failed to create the chat: {e:?}");
                imp.toast_overlay
                    .add_toast(adw::Toast::builder().title(e.message).timeout(5).build());
            }
        }
    }

    /// Closes the dialog, has the new chat opened and tells about the
    /// members that could not be added.
    fn created(&self, session: &model::ClientStateSession, chat_id: ChatId, failed: &[UserId]) {
        let window = self.root().and_downcast::<ui::Window>();
        self.emit_by_name::<()>("chat-created", &[&chat_id]);
        self.close();

        if failed.is_empty() {
            return;
        }
        let names = failed
            .iter()
            .map(|id| strings::user_display_name(&session.user_or_fetch(*id), true))
            .collect::<Vec<_>>()
            .join(", ");
        let text = ngettext_f(
            "{names} was not added: their privacy settings do not allow it",
            "{names} were not added: their privacy settings do not allow it",
            failed.len() as u32,
            &[("names", &names)],
        );
        match window {
            Some(window) => window.add_toast(adw::Toast::builder().title(text).timeout(10).build()),
            None => log::warn!("{text}"),
        }
    }

    pub(crate) fn connect_chat_created<F: Fn(&Self, ChatId) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("chat-created", true, move |values| {
            let obj = values[0].get().unwrap();
            let chat_id = values[1].get().unwrap();
            f(obj, chat_id);
            None
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_of_new_chats() {
        assert!(is_valid_title("Team"));
        assert!(is_valid_title("  Team  "));
        assert!(!is_valid_title(""));
        assert!(!is_valid_title("   "));
        assert!(is_valid_title(&"я".repeat(128)));
        assert!(!is_valid_title(&"я".repeat(129)));

        assert!(is_valid_description(""));
        assert!(is_valid_description(&"я".repeat(255)));
        assert!(!is_valid_description(&"я".repeat(256)));
    }
}

/// The checks of the dialog that need GTK, see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    use crate::model::test_support::*;

    eprintln!("new group and channel dialog");

    isolated(|| {
        let session = session();
        add_user(&session, 42);
        add_user(&session, 43);
        let user = |id| session.try_user(id).unwrap();

        // A group: the members first (none needed), then the name.
        let dialog = NewChatDialog::with_kind(&session, NewChatKind::Group);
        assert_eq!(dialog.page().as_deref(), Some("members"));
        assert!(!dialog.contacts_loaded());

        dialog.set_contacts(vec![user(43), user(42)]);
        assert!(dialog.contacts_loaded());
        let imp = dialog.imp();
        assert_eq!(
            imp.members_stack.visible_child_name().as_deref(),
            Some("list")
        );

        assert!(dialog.toggle_member(42));
        assert!(dialog.toggle_member(43));
        assert!(dialog.toggle_member(42));
        assert_eq!(dialog.selected_members(), vec![43]);
        assert!(!dialog.toggle_member(7), "not a contact");

        // A search keeps the chosen members, and their rows checked.
        imp.search_entry.set_text("no such contact");
        imp.on_search_changed();
        assert_eq!(
            imp.members_stack.visible_child_name().as_deref(),
            Some("empty")
        );
        imp.search_entry.set_text("");
        imp.on_search_changed();
        assert_eq!(
            imp.members_stack.visible_child_name().as_deref(),
            Some("list")
        );
        assert_eq!(dialog.selected_members(), vec![43]);
        fn check_of(widget: &gtk::Widget) -> Option<gtk::CheckButton> {
            if let Some(check) = widget.downcast_ref::<gtk::CheckButton>() {
                return Some(check.clone());
            }
            let mut child = widget.first_child();
            while let Some(c) = child {
                if let Some(check) = check_of(&c) {
                    return Some(check);
                }
                child = c.next_sibling();
            }
            None
        }
        let checked: Vec<bool> = (0..2)
            .map(|i| {
                let row = imp.members_list.row_at_index(i).unwrap();
                check_of(row.upcast_ref()).unwrap().is_active()
            })
            .collect();
        assert_eq!(checked.iter().filter(|c| **c).count(), 1, "{checked:?}");

        dialog.activate_action("new-chat.next", None).unwrap();
        assert_eq!(dialog.page().as_deref(), Some("details"));
        assert!(
            !imp.description_row.is_visible(),
            "groups have no description"
        );
        assert!(!dialog.can_create(), "a name is needed");
        dialog.set_details("   ", "");
        assert!(!dialog.can_create(), "a name of spaces only");
        dialog.set_details("Team", "");
        assert!(dialog.can_create());

        // A channel: the name and the description at once.
        let dialog = NewChatDialog::with_kind(&session, NewChatKind::Channel);
        assert_eq!(dialog.page().as_deref(), Some("details"));
        assert!(dialog.imp().description_row.is_visible());
        assert!(!dialog.can_create());
        dialog.set_details("News", "What is new");
        assert!(dialog.can_create());
    });
}
