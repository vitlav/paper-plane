use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::UserId;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::User)]
    pub(crate) struct User {
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<UserId>,
        #[property(get)]
        pub(super) user_type: RefCell<model::BoxedUserType>,
        #[property(get)]
        pub(super) first_name: RefCell<String>,
        #[property(get)]
        pub(super) last_name: RefCell<String>,
        #[property(get)]
        pub(super) username: RefCell<String>,
        #[property(get)]
        pub(super) phone_number: RefCell<String>,
        #[property(get)]
        pub(super) avatar: RefCell<Option<model::Avatar>>,
        #[property(get)]
        pub(super) status: RefCell<model::BoxedUserStatus>,
        /// The menu button of a bot that opens a Mini App, from its full info.
        #[cfg(feature = "mini-apps")]
        #[property(get, nullable)]
        pub(super) bot_menu_button: RefCell<Option<model::BoxedBotMenuButton>>,
        /// The commands of a bot, from its full info.
        #[property(get)]
        pub(super) bot_commands: RefCell<model::BoxedBotCommands>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for User {
        const NAME: &'static str = "User";
        type Type = super::User;
    }

    impl ObjectImpl for User {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }
}

glib::wrapper! {
    pub(crate) struct User(ObjectSubclass<imp::User>);
}

impl User {
    /// Creates a bare placeholder user with only its id, used when a user is
    /// referenced before TDLib has delivered it. All other properties take their
    /// defaults until [`Self::update`] fills them in from a real `getUser`.
    pub(crate) fn new_placeholder(session: &model::ClientStateSession, id: UserId) -> Self {
        glib::Object::builder()
            .property("session", session)
            .property("id", id)
            .build()
    }

    pub(crate) fn new(session: &model::ClientStateSession, td_user: tdlib::types::User) -> Self {
        let obj: Self = glib::Object::builder()
            .property("session", session)
            .property("id", td_user.id)
            .build();

        let imp = obj.imp();

        imp.user_type.replace(model::BoxedUserType(td_user.r#type));
        imp.first_name.replace(td_user.first_name);
        imp.last_name.replace(td_user.last_name);
        imp.username.replace(
            td_user
                .usernames
                .map(|u| u.editable_username)
                .unwrap_or_default(),
        );
        imp.phone_number.replace(td_user.phone_number);
        imp.avatar
            .replace(td_user.profile_photo.map(model::Avatar::from));
        imp.status.replace(model::BoxedUserStatus(td_user.status));

        obj
    }

    pub(crate) fn session_(&self) -> model::ClientStateSession {
        self.session().unwrap()
    }

    fn set_type(&self, user_type: model::BoxedUserType) {
        if self.user_type() == user_type {
            return;
        }
        self.imp().user_type.replace(user_type);
        self.notify_user_type();
    }

    fn set_first_name(&self, first_name: String) {
        if self.first_name() == first_name {
            return;
        }
        self.imp().first_name.replace(first_name);
        self.notify_first_name();
    }

    fn set_last_name(&self, last_name: String) {
        if self.last_name() == last_name {
            return;
        }
        self.imp().last_name.replace(last_name);
        self.notify_last_name();
    }

    fn set_username(&self, username: String) {
        if self.username() == username {
            return;
        }
        self.imp().username.replace(username);
        self.notify_username();
    }

    fn set_phone_number(&self, phone_number: String) {
        if self.phone_number() == phone_number {
            return;
        }
        self.imp().phone_number.replace(phone_number);
        self.notify_phone_number();
    }

    fn set_avatar(&self, avatar: Option<model::Avatar>) {
        if self.avatar() == avatar {
            return;
        }
        self.imp().avatar.replace(avatar);
        self.notify_avatar();
    }

    fn set_status(&self, status: model::BoxedUserStatus) {
        if self.status() == status {
            return;
        }
        self.imp().status.replace(status);
        self.notify_status();
    }

    pub(crate) fn update(&self, td_user: tdlib::types::User) {
        self.set_type(model::BoxedUserType(td_user.r#type));
        self.set_first_name(td_user.first_name);
        self.set_last_name(td_user.last_name);
        self.set_username(
            td_user
                .usernames
                .map(|u| u.editable_username)
                .unwrap_or_default(),
        );
        self.set_phone_number(td_user.phone_number);
        self.set_status(model::BoxedUserStatus(td_user.status));
        self.set_avatar(td_user.profile_photo.map(Into::into));
    }

    pub(crate) fn update_status(&self, status: tdlib::enums::UserStatus) {
        self.set_status(model::BoxedUserStatus(status));
    }

    pub(crate) fn update_full_info(&self, full_info: tdlib::types::UserFullInfo) {
        let commands = full_info
            .bot_info
            .as_ref()
            .map(|info| info.commands.clone())
            .unwrap_or_default();
        self.set_bot_commands(model::BoxedBotCommands(commands));
        #[cfg(feature = "mini-apps")]
        let menu_button = full_info
            .bot_info
            .and_then(|info| info.menu_button)
            .filter(|button| !button.url.is_empty())
            .map(model::BoxedBotMenuButton);
        #[cfg(feature = "mini-apps")]
        self.set_bot_menu_button(menu_button);
    }

    fn set_bot_commands(&self, commands: model::BoxedBotCommands) {
        if *self.imp().bot_commands.borrow() != commands {
            self.imp().bot_commands.replace(commands);
            self.notify_bot_commands();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_bot_commands_for_test(&self, commands: Vec<tdlib::types::BotCommand>) {
        self.set_bot_commands(model::BoxedBotCommands(commands));
    }

    #[cfg(feature = "mini-apps")]
    fn set_bot_menu_button(&self, menu_button: Option<model::BoxedBotMenuButton>) {
        if *self.imp().bot_menu_button.borrow() != menu_button {
            self.imp().bot_menu_button.replace(menu_button);
            self.notify_bot_menu_button();
        }
    }

    #[cfg(all(test, feature = "mini-apps"))]
    pub(crate) fn set_bot_menu_button_for_test(&self, button: Option<tdlib::types::BotMenuButton>) {
        self.set_bot_menu_button(button.map(model::BoxedBotMenuButton));
    }

    /// Fetches the full info of the user; TDLib answers from its cache when it
    /// can, and sends `updateUserFullInfo` when it changes.
    pub(crate) async fn load_full_info(&self) {
        let Some(client_id) = self
            .session()
            .and_then(|session| session.client())
            .map(|client| client.id())
        else {
            return;
        };
        match tdlib::functions::get_user_full_info(self.id(), client_id).await {
            Ok(tdlib::enums::UserFullInfo::UserFullInfo(full_info)) => {
                self.update_full_info(full_info)
            }
            Err(e) => log::warn!("Error loading the full info of user {}: {e:?}", self.id()),
        }
    }

    pub(crate) fn is_bot(&self) -> bool {
        matches!(self.user_type().0, tdlib::enums::UserType::Bot(_))
    }
}
