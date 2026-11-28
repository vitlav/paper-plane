use std::cell::Cell;
use std::cell::RefCell;

use glib::prelude::Cast;
use glib::prelude::ObjectExt;
use glib::subclass::prelude::*;
use glib::Properties;
use gtk::glib;

use crate::model;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::ClientStateAuth)]
    pub(crate) struct ClientStateAuth {
        #[property(get, set, nullable, construct_only)]
        pub(super) client: glib::WeakRef<model::Client>,
        #[property(get)]
        pub(super) state: RefCell<Option<glib::Object>>,
        /// Whether the client was already asked to log out (remove-if-auth).
        pub(super) logging_out: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientStateAuth {
        const NAME: &'static str = "ClientStateAuth";
        type Type = super::ClientStateAuth;
    }

    impl ObjectImpl for ClientStateAuth {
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
    pub(crate) struct ClientStateAuth(ObjectSubclass<imp::ClientStateAuth>);
}

impl From<&model::Client> for ClientStateAuth {
    fn from(client: &model::Client) -> Self {
        glib::Object::builder().property("client", client).build()
    }
}

impl ClientStateAuth {
    pub(crate) fn client_(&self) -> model::Client {
        self.client().unwrap()
    }

    fn set_state(&self, state: Option<glib::Object>) {
        if self.state() == state {
            return;
        }
        self.imp().state.replace(state);
        self.notify_state();
    }

    pub(crate) fn reset(&self) {
        self.set_state(Some(model::ClientStateAuthPhoneNumber::from(self).upcast()));
    }

    pub(crate) fn handle_update(&self, update: tdlib::types::UpdateAuthorizationState) {
        use tdlib::enums::AuthorizationState::*;

        // A restored session that needs to log in again is removed, see
        // ClientManager; log it out once, not on every state that follows.
        let client = self.client_();
        if client.remove_if_auth() && !self.imp().logging_out.replace(true) {
            utils::spawn(async move {
                _ = client.log_out().await;
            });
        }

        let state = match update.authorization_state {
            WaitPhoneNumber => model::ClientStateAuthPhoneNumber::from(self).upcast(),
            WaitCode(data) => match self
                .state()
                .and_then(|state| state.downcast::<model::ClientStateAuthCode>().ok())
            {
                Some(state) => {
                    state.set_data(model::BoxedAuthorizationStateWaitCode(data));
                    state
                }
                None => model::ClientStateAuthCode::new(self, data),
            }
            .upcast(),

            WaitOtherDeviceConfirmation(other_device) => match self
                .state()
                .and_then(|state| state.downcast::<model::ClientStateAuthOtherDevice>().ok())
            {
                Some(state) => {
                    state.set_data(model::BoxedAuthorizationStateWaitOtherDeviceConfirmation(
                        other_device,
                    ));
                    state
                }
                None => model::ClientStateAuthOtherDevice::new(self, other_device),
            }
            .upcast(),

            WaitPassword(password) => model::ClientStateAuthPassword::new(self, password).upcast(),
            WaitRegistration(registration) => {
                model::ClientStateAuthRegistration::new(self, registration).upcast()
            }
            // TDLib may ask for a login email address, an email code or a
            // Premium purchase, which are not implemented yet. Keep the current
            // page instead of aborting the whole application.
            other => {
                log::error!("Unsupported state during auth: {other:?}");
                return;
            }
        };
        self.set_state(Some(state));
    }
}

#[cfg(test)]
mod tests {
    use gtk::glib::prelude::*;
    use tdlib::enums::AuthorizationState;
    use tdlib::types;

    use crate::model;
    use crate::model::test_support::*;

    fn state_name(auth: &model::ClientStateAuth) -> String {
        auth.state()
            .map(|s| s.type_().name().to_owned())
            .unwrap_or_default()
    }

    fn update(auth: &model::ClientStateAuth, state: AuthorizationState) {
        auth.handle_update(types::UpdateAuthorizationState {
            authorization_state: state,
        });
    }

    /// TDLib can ask for login steps Paper Plane does not implement (an
    /// email address, a Premium purchase); the login keeps its page instead
    /// of aborting the application (vitlav 74f246d0).
    #[test]
    fn unsupported_states_keep_the_current_page() {
        isolated(|| {
            let client = client();
            let auth = client
                .state()
                .and_downcast::<model::ClientStateAuth>()
                .expect("a new client starts with the login");

            update(&auth, AuthorizationState::WaitPhoneNumber);
            assert_eq!(state_name(&auth), "ClientStateAuthPhoneNumber");

            update(
                &auth,
                AuthorizationState::WaitEmailAddress(types::AuthorizationStateWaitEmailAddress {
                    allow_apple_id: false,
                    allow_google_id: false,
                }),
            );
            assert_eq!(state_name(&auth), "ClientStateAuthPhoneNumber");

            update(
                &auth,
                AuthorizationState::WaitPremiumPurchase(
                    types::AuthorizationStateWaitPremiumPurchase {
                        store_product_id: String::new(),
                        premium_day_count: 30,
                        support_email_address: String::new(),
                        support_email_subject: String::new(),
                    },
                ),
            );
            assert_eq!(state_name(&auth), "ClientStateAuthPhoneNumber");
        });
    }
}
