//! Builders of model objects for unit tests.
//!
//! A [`model::ClientStateSession`] is created without a client manager and
//! without running the main loop, so no request ever reaches TDLib: the
//! objects are fed with the same `Update`s that TDLib would send.

use gtk::glib;
use gtk::glib::prelude::*;
use tdlib::enums;
use tdlib::types;

use crate::model;
use crate::types::ChatId;
use crate::types::MessageId;

/// Runs `f` with a main context of its own as the thread-default one.
///
/// The model objects spawn futures on the thread-default context (to talk to
/// TDLib, which never answers in tests). Without this, they would end up on
/// the global default context, which the GTK test iterates from another
/// thread.
///
/// The context is iterated before it is left, for a while if needed, until
/// nothing is pending on it: the result of an asynchronous operation of GIO
/// (a `GTask`) is a source on this context that holds a reference to the
/// context, and the context, its sources and everything they hold (the
/// futures that wait for TDLib) would never be freed.
pub(crate) fn isolated<R>(f: impl FnOnce() -> R) -> R {
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| {
            let result = f();
            for _ in 0..100 {
                while context.iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(5));
                if !context.pending() {
                    break;
                }
            }
            result
        })
        .expect("a new main context can be acquired")
}

/// Asserts that the widget or the object is freed with the given reference,
/// once the pending sources of the thread-default main context ran: a
/// reference cycle (a strong reference to itself in a closure or a signal
/// handler of an object that outlives it) would keep it alive.
pub(crate) fn assert_freed(object: impl IsA<glib::Object>, what: &str) {
    let weak = object.downgrade();
    drop(object);
    let context = glib::MainContext::ref_thread_default();
    while context.iteration(false) {}
    assert!(weak.upgrade().is_none(), "{what} is not freed");
}

/// The id of the user of the test session.
pub(crate) const ME: i64 = 137;

/// A day, in seconds since the epoch, at noon UTC (2026-11-19).
pub(crate) const DAY: i32 = 1_795_089_600;

pub(crate) fn user(id: i64) -> types::User {
    types::User {
        id,
        first_name: format!("User {id}"),
        last_name: String::new(),
        usernames: None,
        phone_number: String::new(),
        status: enums::UserStatus::Empty,
        profile_photo: None,
        accent_color_id: 0,
        background_custom_emoji_id: 0,
        upgraded_gift_colors: None,
        profile_accent_color_id: -1,
        profile_background_custom_emoji_id: 0,
        emoji_status: None,
        is_contact: false,
        is_mutual_contact: false,
        is_close_friend: false,
        verification_status: None,
        is_premium: false,
        is_support: false,
        restriction_info: None,
        active_story_state: None,
        restricts_new_chats: false,
        paid_message_star_count: 0,
        have_access: true,
        r#type: enums::UserType::Regular,
        language_code: String::new(),
        added_to_attachment_menu: false,
    }
}

/// A client without a client manager; its state starts as `ClientStateAuth`.
pub(crate) fn client() -> model::Client {
    glib::Object::builder()
        .property("remove-if-auth", false)
        .property("id", 0)
        .property(
            "database-info",
            model::BoxedDatabaseInfo(model::DatabaseInfo {
                directory_base_name: "test".to_owned(),
                use_test_dc: true,
            }),
        )
        .build()
}

/// A session of the user [`ME`] that is fed by hand.
pub(crate) fn session() -> model::ClientStateSession {
    let client = client();
    let session = model::ClientStateSession::new(&client, user(ME));
    // The session refers to its client weakly; in the application the client
    // manager owns it. Here the session keeps it alive.
    unsafe { session.set_data("test-client", client) };
    session
}

fn permissions() -> types::ChatPermissions {
    types::ChatPermissions {
        can_send_basic_messages: true,
        can_send_audios: true,
        can_send_documents: true,
        can_send_photos: true,
        can_send_videos: true,
        can_send_video_notes: true,
        can_send_voice_notes: true,
        can_send_polls: true,
        can_send_other_messages: true,
        can_add_link_previews: true,
        can_react_to_messages: true,
        can_edit_tag: false,
        can_change_info: false,
        can_invite_users: false,
        can_pin_messages: false,
        can_create_topics: false,
    }
}

pub(crate) fn notification_settings() -> types::ChatNotificationSettings {
    types::ChatNotificationSettings {
        use_default_mute_for: true,
        mute_for: 0,
        use_default_sound: true,
        sound_id: 0,
        use_default_show_preview: true,
        show_preview: true,
        use_default_mute_stories: true,
        mute_stories: false,
        use_default_story_sound: true,
        story_sound_id: 0,
        use_default_show_story_poster: true,
        show_story_poster: false,
        use_default_disable_pinned_message_notifications: true,
        disable_pinned_message_notifications: false,
        use_default_disable_mention_notifications: true,
        disable_mention_notifications: false,
    }
}

/// Adds the private chat with [`ME`] (the Saved Messages) to the session.
pub(crate) fn add_chat(session: &model::ClientStateSession, id: ChatId) -> model::Chat {
    add_private_chat(session, id, ME, "Saved Messages")
}

/// Adds a user to the session.
pub(crate) fn add_user(session: &model::ClientStateSession, id: i64) {
    session.handle_update(enums::Update::User(types::UpdateUser { user: user(id) }));
}

/// Adds the private chat with the user `user_id`, who must be known to the
/// session (see [`add_user`]).
pub(crate) fn add_private_chat(
    session: &model::ClientStateSession,
    id: ChatId,
    user_id: i64,
    title: &str,
) -> model::Chat {
    add_chat_of_type(
        session,
        id,
        enums::ChatType::Private(types::ChatTypePrivate { user_id }),
        title,
    )
}

/// Adds a secret chat with the user `user_id`, who must be known to the
/// session (see [`add_user`]).
pub(crate) fn add_secret_chat(
    session: &model::ClientStateSession,
    id: ChatId,
    secret_chat_id: i32,
    user_id: i64,
) -> model::Chat {
    session.handle_update(enums::Update::SecretChat(types::UpdateSecretChat {
        secret_chat: types::SecretChat {
            id: secret_chat_id,
            user_id,
            state: enums::SecretChatState::Ready,
            is_outbound: true,
            key_hash: String::new(),
            layer: 0,
        },
    }));
    add_chat_of_type(
        session,
        id,
        enums::ChatType::Secret(types::ChatTypeSecret {
            secret_chat_id,
            user_id,
        }),
        "Secret",
    )
}

/// Adds a basic group chat in which the user has the member `status`.
pub(crate) fn add_basic_group_chat(
    session: &model::ClientStateSession,
    id: ChatId,
    basic_group_id: i64,
    status: enums::ChatMemberStatus,
) -> model::Chat {
    session.handle_update(enums::Update::BasicGroup(types::UpdateBasicGroup {
        basic_group: types::BasicGroup {
            id: basic_group_id,
            member_count: 2,
            status,
            is_active: true,
            upgraded_to_supergroup_id: 0,
        },
    }));
    add_chat_of_type(
        session,
        id,
        enums::ChatType::BasicGroup(types::ChatTypeBasicGroup { basic_group_id }),
        "Group",
    )
}

/// Adds a forum supergroup chat with the id `id`, whose supergroup has the
/// id `-id`.
pub(crate) fn add_forum_chat(session: &model::ClientStateSession, id: ChatId) -> model::Chat {
    let supergroup_id = -id;
    session.handle_update(enums::Update::Supergroup(types::UpdateSupergroup {
        supergroup: types::Supergroup {
            id: supergroup_id,
            #[cfg(tdlib_1_8_71)]
            has_forum_sidebar: false,
            usernames: None,
            date: DAY,
            status: enums::ChatMemberStatus::Member(types::ChatMemberStatusMember {
                member_until_date: 0,
            }),
            member_count: 137,
            boost_level: 0,
            has_automatic_translation: false,
            has_linked_chat: false,
            has_location: false,
            sign_messages: false,
            show_message_sender: false,
            join_to_send_messages: false,
            join_by_request: false,
            is_slow_mode_enabled: false,
            is_channel: false,
            is_broadcast_group: false,
            is_forum: true,
            is_direct_messages_group: false,
            is_administered_direct_messages_group: false,
            verification_status: None,
            has_direct_messages_group: false,
            has_forum_tabs: false,
            restriction_info: None,
            paid_message_star_count: 0,
            active_story_state: None,
        },
    }));
    add_chat_of_type(
        session,
        id,
        enums::ChatType::Supergroup(types::ChatTypeSupergroup {
            supergroup_id,
            is_channel: false,
        }),
        "Forum",
    )
}

/// A topic of the forum `chat_id` without messages.
pub(crate) fn forum_topic(
    chat_id: ChatId,
    id: i32,
    name: &str,
    order: i64,
    is_general: bool,
) -> types::ForumTopic {
    types::ForumTopic {
        info: types::ForumTopicInfo {
            chat_id,
            forum_topic_id: id,
            name: name.to_owned(),
            icon: types::ForumTopicIcon {
                color: 0x6FB9F0,
                custom_emoji_id: 0,
            },
            creation_date: DAY,
            creator_id: enums::MessageSender::User(types::MessageSenderUser { user_id: ME }),
            is_general,
            is_outgoing: false,
            is_closed: false,
            is_hidden: false,
            is_name_implicit: false,
        },
        last_message: None,
        order,
        is_pinned: false,
        unread_count: 0,
        last_read_inbox_message_id: 0,
        last_read_outbox_message_id: 0,
        unread_mention_count: 0,
        unread_reaction_count: 0,
        unread_poll_vote_count: 0,
        notification_settings: notification_settings(),
        draft_message: None,
    }
}

/// A text message of the forum `chat_id` in the topic `topic_id`.
pub(crate) fn topic_message(
    chat_id: ChatId,
    id: MessageId,
    topic_id: i32,
    content: &str,
) -> types::Message {
    types::Message {
        topic_id: Some(enums::MessageTopic::Forum(types::MessageTopicForum {
            forum_topic_id: topic_id,
        })),
        ..message(chat_id, id, DAY, 0, text(content))
    }
}

/// The forward info of a message originally sent by the user `user_id`.
pub(crate) fn forwarded_from(user_id: i64) -> Option<types::MessageForwardInfo> {
    Some(types::MessageForwardInfo {
        origin: enums::MessageOrigin::User(types::MessageOriginUser {
            sender_user_id: user_id,
        }),
        date: DAY - 60,
        source: None,
        public_service_announcement_type: String::new(),
    })
}

/// The id of Telegram's "Replies" service account and chat.
pub(crate) const REPLIES: i64 = 1271266957;

/// A reply in the Replies chat: a message of the Replies account forwarded
/// from the user `author`.
pub(crate) fn replies_reply(id: MessageId, author: i64) -> types::Message {
    let mut reply = message(REPLIES, id, DAY, 0, text("a reply"));
    reply.sender_id = enums::MessageSender::User(types::MessageSenderUser { user_id: REPLIES });
    reply.is_outgoing = false;
    reply.forward_info = forwarded_from(author);
    reply
}

fn add_chat_of_type(
    session: &model::ClientStateSession,
    id: ChatId,
    r#type: enums::ChatType,
    title: &str,
) -> model::Chat {
    let chat = types::Chat {
        id,
        r#type,
        title: title.to_owned(),
        photo: None,
        accent_color_id: 0,
        background_custom_emoji_id: 0,
        upgraded_gift_colors: None,
        profile_accent_color_id: -1,
        profile_background_custom_emoji_id: 0,
        permissions: permissions(),
        last_message: None,
        positions: vec![],
        chat_lists: vec![],
        message_sender_id: None,
        block_list: None,
        has_protected_content: false,
        is_translatable: false,
        is_marked_as_unread: false,
        view_as_topics: false,
        #[cfg(tdlib_1_8_69)]
        has_welcome_messages: false,
        has_scheduled_messages: false,
        can_be_deleted_only_for_self: true,
        can_be_deleted_for_all_users: false,
        can_be_reported: false,
        default_disable_notification: false,
        unread_count: 0,
        last_read_inbox_message_id: 0,
        last_read_outbox_message_id: 0,
        unread_mention_count: 0,
        unread_reaction_count: 0,
        unread_poll_vote_count: 0,
        notification_settings: notification_settings(),
        available_reactions: enums::ChatAvailableReactions::All(types::ChatAvailableReactionsAll {
            max_reaction_count: 11,
        }),
        message_auto_delete_time: 0,
        emoji_status: None,
        background: None,
        theme: None,
        action_bar: None,
        business_bot_manage_bar: None,
        video_chat: types::VideoChat {
            group_call_id: 0,
            has_participants: false,
            default_participant_id: None,
        },
        pending_join_requests: None,
        reply_markup_message_id: 0,
        draft_message: None,
        #[cfg(tdlib_1_8_71)]
        text_composition_parameters: None,
        client_data: String::new(),
    };

    session.handle_update(enums::Update::NewChat(types::UpdateNewChat { chat }));
    session.try_chat(id).expect("the new chat is known")
}

pub(crate) fn formatted_text(text: &str) -> types::FormattedText {
    types::FormattedText {
        text: text.to_owned(),
        entities: vec![],
    }
}

pub(crate) fn text(text: &str) -> enums::MessageContent {
    enums::MessageContent::MessageText(types::MessageText {
        text: formatted_text(text),
        link_preview: None,
        link_preview_options: None,
    })
}

pub(crate) fn file(id: i32) -> types::File {
    types::File {
        id,
        size: 1000,
        expected_size: 1000,
        local: types::LocalFile {
            path: String::new(),
            can_be_downloaded: true,
            can_be_deleted: false,
            is_downloading_active: false,
            is_downloading_completed: false,
            download_offset: 0,
            downloaded_prefix_size: 0,
            downloaded_size: 0,
        },
        remote: types::RemoteFile {
            id: String::new(),
            unique_id: String::new(),
            is_uploading_active: false,
            is_uploading_completed: true,
            uploaded_size: 1000,
        },
    }
}

pub(crate) fn photo(caption: &str) -> enums::MessageContent {
    enums::MessageContent::MessagePhoto(types::MessagePhoto {
        photo: types::Photo {
            has_stickers: false,
            minithumbnail: None,
            sizes: vec![types::PhotoSize {
                r#type: "x".to_owned(),
                photo: file(1),
                width: 800,
                height: 600,
                progressive_sizes: vec![],
            }],
        },
        video: None,
        caption: formatted_text(caption),
        show_caption_above_media: false,
        has_spoiler: false,
        is_secret: false,
    })
}

/// A message of [`ME`] in the chat `chat_id`, sent at `date`.
pub(crate) fn message(
    chat_id: ChatId,
    id: MessageId,
    date: i32,
    media_album_id: i64,
    content: enums::MessageContent,
) -> types::Message {
    types::Message {
        id,
        sender_id: enums::MessageSender::User(types::MessageSenderUser { user_id: ME }),
        #[cfg(tdlib_1_8_69)]
        receiver_id: None,
        chat_id,
        sending_state: None,
        scheduling_state: None,
        is_outgoing: true,
        is_pinned: false,
        is_from_offline: false,
        can_be_saved: true,
        has_timestamped_media: false,
        is_channel_post: false,
        is_paid_star_suggested_post: false,
        #[cfg(not(tdlib_1_8_69))]
        is_paid_ton_suggested_post: false,
        #[cfg(tdlib_1_8_69)]
        is_paid_gram_suggested_post: false,
        contains_unread_mention: false,
        contains_unread_poll_votes: false,
        date,
        edit_date: 0,
        forward_info: None,
        import_info: None,
        interaction_info: None,
        unread_reactions: vec![],
        fact_check: None,
        suggested_post_info: None,
        reply_to: None,
        topic_id: None,
        self_destruct_type: None,
        self_destruct_in: 0.0,
        auto_delete_in: 0.0,
        via_bot_user_id: 0,
        guest_bot_caller_id: None,
        sender_business_bot_user_id: 0,
        sender_boost_count: 0,
        sender_tag: String::new(),
        paid_message_star_count: 0,
        author_signature: String::new(),
        media_album_id,
        effect_id: 0,
        restriction_info: None,
        summary_language_code: String::new(),
        content,
        #[cfg(tdlib_1_8_69)]
        ephemeral_content: None,
        reply_markup: None,
    }
}

/// Sends `message` to the session as an `updateNewMessage`.
pub(crate) fn new_message(session: &model::ClientStateSession, message: types::Message) {
    session.handle_update(enums::Update::NewMessage(types::UpdateNewMessage {
        message,
    }));
}

/// Sends a permanent deletion of the messages to the session.
pub(crate) fn delete_messages(
    session: &model::ClientStateSession,
    chat_id: ChatId,
    message_ids: &[MessageId],
) {
    session.handle_update(enums::Update::DeleteMessages(types::UpdateDeleteMessages {
        chat_id,
        message_ids: message_ids.to_vec(),
        is_permanent: true,
        from_cache: false,
    }));
}

pub(crate) fn video(caption: &str) -> enums::MessageContent {
    enums::MessageContent::MessageVideo(types::MessageVideo {
        video: types::Video {
            duration: 137,
            width: 640,
            height: 360,
            file_name: "clip.mp4".to_owned(),
            mime_type: "video/mp4".to_owned(),
            has_stickers: false,
            supports_streaming: true,
            minithumbnail: None,
            thumbnail: None,
            video: file(2),
        },
        alternative_videos: vec![],
        storyboards: vec![],
        cover: None,
        start_timestamp: 0,
        caption: formatted_text(caption),
        show_caption_above_media: false,
        has_spoiler: false,
        is_secret: false,
    })
}

pub(crate) fn live_location(live_period: i32) -> enums::MessageContent {
    enums::MessageContent::MessageLiveLocation(types::MessageLiveLocation {
        location: types::LiveLocation {
            location: types::Location {
                latitude: 52.37,
                longitude: 4.89,
                horizontal_accuracy: 0.0,
            },
            live_period,
            heading: 0,
            proximity_alert_radius: 0,
        },
        expires_in: live_period,
    })
}

/// Sets the draft of a chat, as `updateChatDraftMessage` does.
pub(crate) fn set_draft(session: &model::ClientStateSession, chat_id: ChatId, text: &str) {
    session.handle_update(enums::Update::ChatDraftMessage(
        types::UpdateChatDraftMessage {
            chat_id,
            draft_message: Some(types::DraftMessage {
                reply_to: None,
                date: DAY,
                content: enums::DraftMessageContent::Text(types::DraftMessageContentText {
                    text: formatted_text(text),
                    link_preview_options: None,
                }),
                effect_id: 0,
                suggested_post_info: None,
            }),
            positions: vec![],
        },
    ));
}

/// A downloaded photo file: a small PNG image at a temporary path.
pub(crate) fn downloaded_photo_file(id: i32) -> types::File {
    use gtk::gdk;
    use gtk::glib;
    use gtk::prelude::*;

    let texture = gdk::MemoryTexture::new(
        4,
        3,
        gdk::MemoryFormat::R8g8b8,
        &glib::Bytes::from_owned(vec![200u8; 4 * 3 * 3]),
        4 * 3,
    );
    let path = std::env::temp_dir().join(format!("paper-plane-test-photo-{id}.png"));
    texture.save_to_png(&path).unwrap();
    let mut file = file(id);
    file.local.path = path.to_str().unwrap().to_owned();
    file.local.is_downloading_completed = true;
    file.local.downloaded_size = file.size;
    file
}
