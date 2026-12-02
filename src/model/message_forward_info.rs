use std::cell::OnceCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::MessageId;

#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "MessageForwardOrigin")]
pub(crate) enum MessageForwardOrigin {
    User(model::User),
    Chat {
        // author_signature: String,
        chat: model::Chat,
    },
    Channel {
        // author_signature: String,
        chat: model::Chat,
        // Using a WeakRef here as messages can be deleted.
        // message: WeakRef<Message>,
    },
    HiddenUser {
        sender_name: String,
    },
}

impl MessageForwardOrigin {
    pub(crate) fn id(&self) -> Option<MessageId> {
        Some(match self {
            Self::User(user) => user.id(),
            Self::Chat { chat, .. } | Self::Channel { chat, .. } => chat.id(),
            _ => return None,
        })
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::MessageForwardInfo)]
    pub(crate) struct MessageForwardInfo {
        #[property(get, set, construct_only)]
        pub(super) date: OnceCell<i32>,
        #[property(get, set, construct_only)]
        pub(super) origin: OnceCell<model::MessageForwardOrigin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageForwardInfo {
        const NAME: &'static str = "MessageForwardInfo";
        type Type = super::MessageForwardInfo;
    }

    impl ObjectImpl for MessageForwardInfo {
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
    pub(crate) struct MessageForwardInfo(ObjectSubclass<imp::MessageForwardInfo>);
}

impl MessageForwardInfo {
    pub(crate) fn new(chat: &model::Chat, forward_info: tdlib::types::MessageForwardInfo) -> Self {
        use tdlib::enums::MessageOrigin::*;

        let session = chat.session_();

        // An origin chat that the session does not know (yet) is shown like a
        // hidden user with the author signature instead of panicking: replies
        // of TDLib can overtake the `updateNewChat` that introduces it.
        let unknown_chat = |chat_id, author_signature: String| {
            log::warn!(
                "Unknown origin chat {chat_id} of a forwarded message in chat {}",
                chat.id()
            );
            MessageForwardOrigin::HiddenUser {
                sender_name: author_signature,
            }
        };

        let origin = match forward_info.origin {
            // A user may not be loaded yet either (getChatHistory), see
            // ClientStateSession::user_or_fetch.
            User(data) => MessageForwardOrigin::User(session.user_or_fetch(data.sender_user_id)),
            Chat(data) => match session.try_chat(data.sender_chat_id) {
                Some(chat) => MessageForwardOrigin::Chat {
                    // author_signature: data.author_signature,
                    chat,
                },
                None => unknown_chat(data.sender_chat_id, data.author_signature),
            },
            Channel(data) => match session.try_chat(data.chat_id) {
                // let message = {
                //     let weak = glib::WeakRef::new();
                //     weak.set(chat.history().message_by_id(data.message_id).as_ref());
                //     weak
                // };
                Some(chat) => MessageForwardOrigin::Channel {
                    // author_signature: data.author_signature,
                    chat,
                    // message,
                },
                None => unknown_chat(data.chat_id, data.author_signature),
            },
            HiddenUser(data) => MessageForwardOrigin::HiddenUser {
                sender_name: data.sender_name,
            },
        };

        glib::Object::builder()
            .property("date", forward_info.date)
            .property("origin", origin)
            .build()
    }
}
