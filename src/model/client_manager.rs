use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use gio::subclass::prelude::*;
use glib::subclass::Signal;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use indexmap::IndexMap;

use crate::model;
use crate::types::ClientId;
use crate::utils;
use crate::APPLICATION_OPTS;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ClientManager(
        pub(super) RefCell<IndexMap<i32, model::Client>>,
        /// Clients that still have to report `authorizationStateClosed` while
        /// the application is quitting (`None` when not quitting).
        pub(super) RefCell<Option<HashSet<ClientId>>>,
    );

    #[glib::object_subclass]
    impl ObjectSubclass for ClientManager {
        const NAME: &'static str = "ClientManager";
        type Type = super::ClientManager;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ClientManager {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("client-removed")
                        .param_types([model::Client::static_type()])
                        .build(),
                    Signal::builder("client-logged-in")
                        .param_types([model::Client::static_type()])
                        .build(),
                    Signal::builder("update-notification-group")
                        .param_types([
                            model::BoxedUpdateNotificationGroup::static_type(),
                            model::ClientStateSession::static_type(),
                        ])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            // ####################################################################################
            // # Start the tdlib thread.                                                          #
            // ####################################################################################
            obj.start_tdlib_thread();

            // ####################################################################################
            // # Load the sessions from the data directory.                                       #
            // ####################################################################################
            match analyze_data_dir() {
                Err(e) => panic!("Could not initialize data directory: {e}"),
                Ok(database_infos) => {
                    // Sessions of the test data centers and of the production ones are kept
                    // apart: with --test-dc only the test sessions are loaded, without it only
                    // the production ones.
                    let test_dc = APPLICATION_OPTS.get().unwrap().test_dc;
                    let database_infos = sessions_of_dc(database_infos, test_dc);

                    if database_infos.is_empty() {
                        obj.add_new_client(APPLICATION_OPTS.get().unwrap().test_dc);
                    } else {
                        let remove_if_auth = database_infos.len() > 1;
                        database_infos.into_iter().for_each(|database_info| {
                            obj.add_client(tdlib::create_client(), database_info, remove_if_auth);
                        });
                    }
                }
            }
        }
    }

    impl ListModelImpl for ClientManager {
        fn item_type(&self) -> glib::Type {
            model::Client::static_type()
        }

        fn n_items(&self) -> u32 {
            self.0.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.0
                .borrow()
                .get_index(position as usize)
                .map(|(_, client)| client.to_owned().upcast())
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientManager(ObjectSubclass<imp::ClientManager>) @implements gio::ListModel;
}

impl Default for ClientManager {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ClientManager {
    /// Function that returns all currently logged in users.
    pub(crate) fn sessions(&self) -> Vec<model::ClientStateSession> {
        self.imp()
            .0
            .borrow()
            .values()
            .cloned()
            .filter_map(|client| client.state())
            .filter_map(|client_state| client_state.downcast::<model::ClientStateSession>().ok())
            .collect()
    }

    /// Function that returns all currently logged in users.
    pub(crate) fn logged_in_users(&self) -> Vec<model::User> {
        self.sessions()
            .iter()
            .map(model::ClientStateSession::me_)
            .collect()
    }

    pub(crate) fn first_client(&self) -> Option<model::Client> {
        self.imp().0.borrow().values().next().cloned()
    }

    pub(crate) fn client_by_directory_base_name(
        &self,
        directory_base_name: &str,
    ) -> Option<model::Client> {
        self.imp()
            .0
            .borrow()
            .values()
            .find(|client| directory_base_name == client.database_info().0.directory_base_name)
            .cloned()
    }

    /// This function is used to add a new session for a so far unknown account. This means it will
    /// go through the login process.
    pub(crate) fn add_new_client(&self, use_test_dc: bool) -> model::Client {
        self.add_client(
            tdlib::create_client(),
            model::DatabaseInfo {
                directory_base_name: generate_database_dir_base_name(),
                use_test_dc,
            },
            false,
        )
    }

    fn add_client(
        &self,
        id: ClientId,
        database_info: model::DatabaseInfo,
        remove_if_auth: bool,
    ) -> model::Client {
        let client = model::Client::new(self, remove_if_auth, id, database_info);
        let (position, _) = self.imp().0.borrow_mut().insert_full(
            id,
            // Important: Here, we basically say that we just want to wait for
            // `AuthorizationState::Ready` and skip the login process.
            client.clone(),
        );
        self.items_changed(position as u32, 0, 1);

        client
    }

    pub(super) fn on_client_logged_in(&self, client: &model::Client) {
        self.emit_by_name::<()>("client-logged-in", &[&client]);
    }

    pub(crate) fn connect_client_removed<F: Fn(&Self, &model::Client) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("client-removed", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let client = values[1].get::<model::Client>().unwrap();
            f(&obj, &client);

            None
        })
    }

    pub(crate) fn connect_client_logged_in<F: Fn(&Self, &model::Client) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("client-logged-in", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let client = values[1].get::<model::Client>().unwrap();
            f(&obj, &client);

            None
        })
    }

    pub(crate) fn connect_update_notification_group<
        F: Fn(&Self, model::BoxedUpdateNotificationGroup, &model::ClientStateSession) + 'static,
    >(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("update-notification-group", true, move |values| {
            let obj: &Self = values[0].get().unwrap();
            let notification_group: model::BoxedUpdateNotificationGroup = values[1].get().unwrap();
            let session: &model::ClientStateSession = values[2].get().unwrap();

            f(obj, notification_group, session);

            None
        })
    }

    pub(crate) fn remove_client(&self, client: &model::Client) {
        let mut list = self.imp().0.borrow_mut();
        if let Some((position, _, _)) = list.swap_remove_full(&client.id()) {
            drop(list);
            self.items_changed(position as u32, 1, 0);
            self.emit_by_name::<()>("client-removed", &[&client]);
        }
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update, id: ClientId) {
        // The map is not borrowed while the update is handled: handlers of
        // the notification group and the client itself may use the manager.
        let client = self.imp().0.borrow().get(&id).cloned();
        if let Some(client) = client {
            if let tdlib::enums::Update::NotificationGroup(group) = update {
                log::debug!(
                    "Received notification group {} for chat {}: {} added, {} removed",
                    group.notification_group_id,
                    group.chat_id,
                    group.added_notifications.len(),
                    group.removed_notification_ids.len()
                );
                if let Some((group, session)) = notification_session(&client, group) {
                    self.emit_by_name::<()>(
                        "update-notification-group",
                        &[&model::BoxedUpdateNotificationGroup(group), &session],
                    );
                }
            } else {
                if matches!(
                    &update,
                    tdlib::enums::Update::AuthorizationState(state)
                        if state.authorization_state == tdlib::enums::AuthorizationState::Closed)
                {
                    if let Some(closing) = self.imp().1.borrow_mut().as_mut() {
                        // Closed because the application is quitting: keep the session
                        closing.remove(&id);
                    } else {
                        client.remove();
                    }
                } else {
                    client.handle_update(update);
                }
            }
        }
    }

    /// Close all TDLib instances and wait until they are closed.
    ///
    /// TDLib must not be running when the process exits: its threads crash in
    /// the static destructors of libtdjson otherwise.
    pub(crate) fn close_all(&self) {
        let imp = self.imp();
        if imp.1.borrow().is_some() {
            return;
        }

        let ids: HashSet<ClientId> = imp.0.borrow().keys().copied().collect();
        if ids.is_empty() {
            return;
        }
        imp.1.replace(Some(ids.clone()));

        for id in ids {
            utils::spawn(async move {
                if let Err(e) = tdlib::functions::close(id).await {
                    log::warn!("Error on closing client {id}: {e:?}");
                }
            });
        }

        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        while imp
            .1
            .borrow()
            .as_ref()
            .is_some_and(|closing| !closing.is_empty())
        {
            if Instant::now() >= deadline {
                log::warn!("Timed out waiting for TDLib clients to close");
                break;
            }
            if !context.iteration(false) {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    fn start_tdlib_thread(&self) {
        let obj = self.downgrade();
        dispatch_updates(tdlib::receive, move |(update, client_id)| {
            if let Some(obj) = obj.upgrade() {
                obj.handle_update(update, client_id);
            }
        });
    }
}

/// Calls `receive` in a thread of its own and hands what it returns to
/// `handle` on the thread-default main context, in the order received, ahead
/// of the futures that wait for the replies of requests.
///
/// TDLib sends the updates about an object before any reply that names it
/// (`updateNewChat`, `updateSupergroup`, `updateSecretChat`, `updateUser`
/// before a search result or a history with that chat or user). The thread
/// resolves a reply directly (`tdlib::receive` wakes the future of the
/// request), so the updates received before the reply have to be handled
/// before that future runs again: they are queued in order and handled by a
/// task of a higher priority than the default one of the request futures,
/// which the main loop dispatches first.
fn dispatch_updates<U: Send + 'static>(
    mut receive: impl FnMut() -> Option<U> + Send + 'static,
    handle: impl Fn(U) + 'static,
) {
    // The updates are boxed: an update is tens of kilobytes, and the channel
    // allocates its blocks of slots on the stack of the sender first, which
    // overflows the stack of the thread.
    let (sender, receiver) = async_channel::unbounded::<Box<U>>();
    glib::MainContext::ref_thread_default().spawn_local_with_priority(
        glib::Priority::HIGH,
        async move {
            while let Ok(update) = receiver.recv().await {
                handle(*update);
            }
        },
    );

    // The channel is unbounded, so try_send() only fails once the main
    // context is gone.
    thread::spawn(move || loop {
        if let Some(update) = receive() {
            if sender.try_send(Box::new(update)).is_err() {
                break;
            }
        }
    });
}

/// This function analyzes the data directory.
///
/// First, it checks whether the directory exists. It will create it and return immediately if
/// it doesn't.
///
/// If the data directory exists, information about the sessions is gathered. This is reading the
/// recently used sessions file and checking the individual session's database directory.
fn analyze_data_dir() -> Result<Vec<model::DatabaseInfo>, anyhow::Error> {
    if !utils::data_dir().exists() {
        // Create the Telegrand data directory if it does not exist and return.
        fs::create_dir_all(utils::data_dir())?;
        return Ok(Vec::new());
    }

    // All directories with the result of reading the session info file.
    let database_infos = fs::read_dir(utils::data_dir())?
        // Remove entries with error
        .filter_map(|res| res.ok())
        // Only consider directories.
        .filter(|entry| entry.path().is_dir())
        // Only consider directories with a "*.binlog" file
        .filter_map(|entry| {
            if entry.path().join("td.binlog").is_file() {
                return Some((entry, false));
            } else if entry.path().join("td_test.binlog").is_file() {
                return Some((entry, true));
            }
            None
        })
        .map(|(entry, use_test_dc)| model::DatabaseInfo {
            directory_base_name: entry
                .path()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
            use_test_dc,
        })
        .collect::<Vec<_>>();

    Ok(database_infos)
}

/// This function generates a new database directory name based on the current UNIX system time
/// (e.g. db1638487692420). In the very unlikely case that a name is already taken it tries to
/// append a number at the end.
fn generate_database_dir_base_name() -> String {
    let database_dir_base_name = format!(
        "db{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("Time went backwards")
            .as_millis()
    );

    // Just to be sure!
    if utils::data_dir().join(&database_dir_base_name).exists() {
        (2..)
            .map(|count| format!("{database_dir_base_name}_{count}"))
            .find(|alternative_base_name| !utils::data_dir().join(alternative_base_name).exists())
            .unwrap()
    } else {
        database_dir_base_name
    }
}

/// The sessions of the test data centers or of the production ones.
fn sessions_of_dc(
    database_infos: Vec<model::DatabaseInfo>,
    test_dc: bool,
) -> Vec<model::DatabaseInfo> {
    database_infos
        .into_iter()
        .filter(|database_info| database_info.use_test_dc == test_dc)
        .collect()
}

/// The session that a notification group of `client` is shown for.
///
/// The session only exists once the reply to `getMe` that follows
/// `authorizationStateReady` arrives, and TDLib may send notification groups
/// before that reply (the updates are handled before the replies). Until then
/// the group is queued with the other updates of the client, which hands it
/// back when its session is created.
fn notification_session(
    client: &model::Client,
    group: tdlib::types::UpdateNotificationGroup,
) -> Option<(
    tdlib::types::UpdateNotificationGroup,
    model::ClientStateSession,
)> {
    match client.state().and_downcast::<model::ClientStateSession>() {
        Some(session) => Some((group, session)),
        None => {
            client
                .imp()
                .queued_updates
                .borrow_mut()
                .push_back(tdlib::enums::Update::NotificationGroup(group));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use glib::clone;

    use super::*;

    fn info(name: &str, use_test_dc: bool) -> model::DatabaseInfo {
        model::DatabaseInfo {
            directory_base_name: name.to_owned(),
            use_test_dc,
        }
    }

    fn names(infos: Vec<model::DatabaseInfo>) -> Vec<String> {
        infos.into_iter().map(|i| i.directory_base_name).collect()
    }

    /// A reply that TDLib sends after an update must not be seen before the
    /// update is handled: the update names the chat that the reply refers
    /// to. Here the "reply" wakes a request future, as `tdlib::receive`
    /// does, right after the update has been received, and the main loop
    /// only runs once both are ready.
    #[test]
    fn updates_are_handled_before_the_replies_that_follow_them() {
        model::test_support::isolated(|| {
            let context = glib::MainContext::ref_thread_default();
            let events = std::rc::Rc::new(RefCell::new(Vec::new()));

            let (reply_sender, reply) = async_channel::bounded::<()>(1);
            context.spawn_local(clone!(
                #[strong]
                events,
                async move {
                    _ = reply.recv().await;
                    events.borrow_mut().push("reply");
                }
            ));
            // The request future waits for its reply before anything is
            // received.
            while context.iteration(false) {}

            let (replied, wait_replied) = std::sync::mpsc::channel();
            let mut step = 0;
            dispatch_updates(
                move || {
                    step += 1;
                    match step {
                        1 => Some("update"),
                        2 => {
                            _ = reply_sender.send_blocking(());
                            _ = replied.send(());
                            None
                        }
                        // Ends the thread once the main context is gone.
                        _ => {
                            thread::sleep(Duration::from_millis(10));
                            Some("tick")
                        }
                    }
                },
                clone!(
                    #[strong]
                    events,
                    move |update| events.borrow_mut().push(update)
                ),
            );
            wait_replied
                .recv_timeout(Duration::from_secs(10))
                .expect("the reply is sent");

            let deadline = Instant::now() + Duration::from_secs(10);
            while !events.borrow().contains(&"reply") && Instant::now() < deadline {
                context.iteration(true);
            }
            let events: Vec<_> = events
                .borrow()
                .iter()
                .copied()
                .filter(|e| *e != "tick")
                .collect();
            assert_eq!(events, ["update", "reply"]);
        });
    }

    /// An update of TDLib is tens of kilobytes; one of 256 KiB is handed
    /// over without overflowing the stack of the receiving thread (2 MiB).
    #[test]
    fn large_updates_reach_the_main_context() {
        model::test_support::isolated(|| {
            let context = glib::MainContext::ref_thread_default();
            let received = std::rc::Rc::new(RefCell::new(None));
            let mut sent = false;
            dispatch_updates(
                // Ends the thread once the main context is gone.
                move || {
                    if sent {
                        thread::sleep(Duration::from_millis(10));
                    }
                    sent = true;
                    Some([7u8; 256 * 1024])
                },
                clone!(
                    #[strong]
                    received,
                    move |update: [u8; 256 * 1024]| {
                        received.replace(Some(update[update.len() - 1]));
                    }
                ),
            );

            let deadline = Instant::now() + Duration::from_secs(10);
            while received.borrow().is_none() && Instant::now() < deadline {
                context.iteration(true);
            }
            assert_eq!(*received.borrow(), Some(7));
        });
    }

    fn notification_group() -> tdlib::types::UpdateNotificationGroup {
        tdlib::types::UpdateNotificationGroup {
            notification_group_id: 1,
            r#type: tdlib::enums::NotificationGroupType::Messages,
            chat_id: 42,
            notification_settings_chat_id: 42,
            notification_sound_id: 0,
            total_count: 1,
            added_notifications: vec![],
            removed_notification_ids: vec![],
        }
    }

    /// A notification group that arrives before the session of its client
    /// exists is queued (the state was unwrapped as a session, which panicked
    /// between authorizationStateReady and the reply to getMe).
    #[test]
    fn notification_groups_wait_for_the_session() {
        model::test_support::isolated(|| {
            let client = model::test_support::client();
            assert!(notification_session(&client, notification_group()).is_none());
            assert!(matches!(
                client.imp().queued_updates.borrow().front(),
                Some(tdlib::enums::Update::NotificationGroup(_))
            ));

            let session = model::test_support::session();
            let client = session.client_();
            client.set_state(session.clone().upcast());
            let (_, for_session) = notification_session(&client, notification_group()).unwrap();
            assert_eq!(for_session, session);

            // The client owns its state now: the reference of the test session
            // to its client would be a cycle, never freed.
            drop(unsafe { session.steal_data::<model::Client>("test-client") });
        });
    }

    #[test]
    fn test_dc_sessions_are_kept_apart() {
        let all = vec![
            info("prod-1", false),
            info("test-1", true),
            info("prod-2", false),
        ];
        assert_eq!(
            names(sessions_of_dc(all.clone(), false)),
            ["prod-1", "prod-2"]
        );
        assert_eq!(names(sessions_of_dc(all, true)), ["test-1"]);
        assert!(sessions_of_dc(vec![info("prod", false)], true).is_empty());
    }
}
