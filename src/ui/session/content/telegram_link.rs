//! Links of Telegram: `tg:` links and the links of t.me open in the
//! application rather than in the browser. TDLib tells what a link is; the
//! links the application cannot open yet go to the browser, after the user
//! confirmed them.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;
use tdlib::enums::InternalLinkType;

use super::bot_keyboard;
use super::mini_app;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;

/// The hosts of the web links of Telegram.
const HOSTS: &[&str] = &["t.me", "telegram.me", "telegram.dog"];

/// Whether `uri` is a link of Telegram: a `tg:` link or a web link of t.me
/// (`username.t.me` included).
pub(crate) fn is_telegram_link(uri: &str) -> bool {
    let Ok(uri) = glib::Uri::parse(uri, glib::UriFlags::NONE) else {
        return false;
    };
    match uri.scheme().to_ascii_lowercase().as_str() {
        "tg" => true,
        "http" | "https" => uri.host().is_some_and(|host| {
            let host = host.to_ascii_lowercase();
            HOSTS
                .iter()
                .any(|known| host == *known || host.ends_with(&format!(".{known}")))
        }),
        _ => false,
    }
}

/// A link given to the application on the command line. GIO makes a file
/// of it, whose URI gains a slash before the query: `tg://resolve/?domain=…`.
pub(crate) fn from_command_line(file: &gio::File) -> String {
    let uri = file.uri().to_string();
    let Some(rest) = uri.strip_prefix("tg://") else {
        return uri;
    };
    match rest.split_once("/?") {
        Some((action, query)) if !action.contains('/') => format!("tg://{action}?{query}"),
        _ => uri,
    }
}

/// The session the widget belongs to, if it is in the view of a session.
pub(crate) fn session_of(widget: &impl IsA<gtk::Widget>) -> Option<model::ClientStateSession> {
    widget
        .ancestor(ui::Session::static_type())
        .and_downcast::<ui::Session>()
        .and_then(|session| session.model())
}

/// Opens `url`: a link of Telegram in the application, any other link in the
/// browser after the user confirmed it.
pub(crate) async fn open_url(widget: &impl IsA<gtk::Widget>, url: &str) {
    match session_of(widget) {
        Some(session) if is_telegram_link(url) => {
            open(widget.upcast_ref(), &session, url, false).await
        }
        _ => bot_keyboard::confirm_and_open_url(widget, url).await,
    }
}

/// Shows a message about a link. A link from outside the application may be
/// opened while the main window is hidden: the window is shown then.
fn notify(widget: &gtk::Widget, title: String) {
    if let Some(window) = widget.root().and_downcast::<gtk::Window>() {
        if !window.is_visible() {
            window.present();
        }
    }
    match widget
        .ancestor(adw::ToastOverlay::static_type())
        .and_downcast::<adw::ToastOverlay>()
    {
        Some(overlay) => overlay.add_toast(
            adw::Toast::builder()
                .title(title)
                .timeout(3)
                .priority(adw::ToastPriority::High)
                .build(),
        ),
        None => log::info!("{title}"),
    }
}

/// Opens a chat in the main window.
fn show_chat(session: &model::ClientStateSession, chat_id: i64) {
    if let Some(application) = gio::Application::default() {
        application.activate_action(
            "select-chat",
            Some(&(session.client_().id(), chat_id).to_variant()),
        );
    }
}

/// The chat of a public username.
async fn public_chat(
    session: &model::ClientStateSession,
    username: &str,
) -> Option<tdlib::types::Chat> {
    tdlib::functions::search_public_chat(username.to_owned(), session.client_().id())
        .await
        .inspect_err(|e| log::info!("No public chat @{username}: {e:?}"))
        .ok()
        .map(|tdlib::enums::Chat::Chat(chat)| chat)
}

/// The bot of a public username.
async fn bot(session: &model::ClientStateSession, username: &str) -> Option<model::User> {
    let chat = public_chat(session, username).await?;
    let tdlib::enums::ChatType::Private(private) = chat.r#type else {
        return None;
    };
    session
        .try_user(private.user_id)
        .filter(|user| user.is_bot())
}

/// Asks a yes/no question about a link.
async fn confirm(widget: &gtk::Widget, heading: String, body: String, accept: &str) -> bool {
    if let Some(window) = widget.root().and_downcast::<gtk::Window>() {
        if !window.is_visible() {
            window.present();
        }
    }
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("accept", accept)]);
    dialog.set_default_response(Some("accept"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("accept", adw::ResponseAppearance::Suggested);
    dialog.choose_future(Some(widget)).await == "accept"
}

/// Opens a link of Telegram in `session`: a chat, a message, a bot, a Mini
/// App, an invitation. The Mini Apps open over `widget`, or in a window of
/// their own when `detached`.
pub(crate) async fn open(
    widget: &gtk::Widget,
    session: &model::ClientStateSession,
    link: &str,
    detached: bool,
) {
    let client_id = session.client_().id();
    let link_type = tdlib::functions::get_internal_link_type(link.to_owned(), client_id).await;
    let opened = match link_type {
        Ok(InternalLinkType::PublicChat(data)) => {
            match public_chat(session, &data.chat_username).await {
                Some(chat) => {
                    show_chat(session, chat.id);
                    true
                }
                None => {
                    notify(widget, gettext("This username does not exist"));
                    return;
                }
            }
        }
        Ok(InternalLinkType::Message(data)) => {
            match tdlib::functions::get_message_link_info(data.url, client_id).await {
                Ok(tdlib::enums::MessageLinkInfo::MessageLinkInfo(info)) if info.chat_id != 0 => {
                    show_chat(session, info.chat_id);
                    true
                }
                _ => {
                    notify(widget, gettext("The message was not found"));
                    return;
                }
            }
        }
        Ok(InternalLinkType::BotStart(data)) => {
            start_bot(widget, session, &data.bot_username, &data.start_parameter).await
        }
        Ok(InternalLinkType::ChatInvite(data)) => {
            join_chat(widget, session, data.invite_link).await;
            return;
        }
        Ok(InternalLinkType::MainWebApp(data)) => match bot(session, &data.bot_username).await {
            Some(bot) => {
                mini_app::open_main(widget, &bot, &data.start_parameter, detached).await;
                true
            }
            None => false,
        },
        Ok(InternalLinkType::WebApp(data)) => match bot(session, &data.bot_username).await {
            Some(bot) => {
                mini_app::open_named(
                    widget,
                    &bot,
                    &data.web_app_short_name,
                    &data.start_parameter,
                    detached,
                )
                .await;
                true
            }
            None => false,
        },
        Ok(other) => {
            log::info!("A link that is not supported yet: {other:?}");
            false
        }
        Err(e) => {
            log::info!("Not a link of Telegram: {e:?}");
            false
        }
    };

    if !opened {
        let scheme = glib::Uri::peek_scheme(link).unwrap_or_default();
        if matches!(scheme.as_str(), "http" | "https") {
            bot_keyboard::confirm_and_open_url(widget, link).await;
        } else {
            notify(widget, gettext("This link is not supported yet"));
        }
    }
}

/// Opens the chat of a bot, and starts it with the parameter of the link if
/// the user agrees.
async fn start_bot(
    widget: &gtk::Widget,
    session: &model::ClientStateSession,
    username: &str,
    parameter: &str,
) -> bool {
    let Some(bot) = bot(session, username).await else {
        return false;
    };
    show_chat(session, bot.id());
    if parameter.is_empty() {
        return true;
    }

    let name = strings::user_display_name(&bot, true);
    if confirm(
        widget,
        gettext_f("Start {bot}?", &[("bot", &name)]),
        gettext("The bot gets the parameter of the link."),
        &gettext("_Start"),
    )
    .await
    {
        if let Err(e) = tdlib::functions::send_bot_start_message(
            bot.id(),
            bot.id(),
            parameter.to_owned(),
            session.client_().id(),
        )
        .await
        {
            log::warn!("Error starting bot {}: {e:?}", bot.id());
            notify(widget, gettext("Could not start the bot"));
        }
    }
    true
}

/// Opens the chat of an invitation, after the user agreed to join it.
async fn join_chat(widget: &gtk::Widget, session: &model::ClientStateSession, link: String) {
    let client_id = session.client_().id();
    let info = match tdlib::functions::check_chat_invite_link(link.clone(), client_id).await {
        Ok(tdlib::enums::ChatInviteLinkInfo::ChatInviteLinkInfo(info)) => info,
        Err(e) => {
            log::info!("Invalid invitation: {e:?}");
            notify(widget, gettext("This invitation is not valid"));
            return;
        }
    };
    // A member already, or a chat that can be seen before joining it
    if info.chat_id != 0 && session.try_chat(info.chat_id).is_some() {
        show_chat(session, info.chat_id);
        return;
    }

    let body = gettext_f(
        "Members: {count}",
        &[("count", &info.member_count.to_string())],
    );
    let (heading, accept) = if info.creates_join_request {
        (
            gettext_f("Ask to Join {chat}?", &[("chat", &info.title)]),
            gettext("_Ask"),
        )
    } else {
        (
            gettext_f("Join {chat}?", &[("chat", &info.title)]),
            gettext("_Join"),
        )
    };
    if !confirm(widget, heading, body, &accept).await {
        return;
    }

    match tdlib::functions::join_chat_by_invite_link(link, client_id).await {
        Ok(tdlib::enums::ChatJoinResult::Success(success)) => show_chat(session, success.chat_id),
        Ok(tdlib::enums::ChatJoinResult::RequestSent) => {
            notify(widget, gettext("The request to join was sent"))
        }
        Ok(tdlib::enums::ChatJoinResult::Declined) => {
            notify(widget, gettext("The request to join was declined"))
        }
        Ok(tdlib::enums::ChatJoinResult::GuardBotApprovalRequired(_)) => {
            notify(widget, gettext("This chat is not supported yet"))
        }
        Err(e) => {
            log::warn!("Error joining a chat: {e:?}");
            notify(widget, gettext("Could not join the chat"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telegram_links() {
        assert!(is_telegram_link("tg://resolve?domain=shop137_bot&startapp"));
        assert!(is_telegram_link("TG://resolve?domain=bot"));
        assert!(is_telegram_link(
            "https://t.me/shop137_bot/app?startapp=137"
        ));
        assert!(is_telegram_link("http://telegram.me/joinchat/abc"));
        assert!(is_telegram_link("https://telegram.dog/durov"));
        assert!(is_telegram_link("https://shop137.t.me"));
        assert!(is_telegram_link("https://T.ME/durov"));
    }

    #[test]
    fn other_links() {
        assert!(!is_telegram_link("https://example.com/t.me"));
        assert!(!is_telegram_link("https://not-t.me/durov"));
        assert!(!is_telegram_link("https://t.me.example.com/durov"));
        assert!(!is_telegram_link("mailto:137@t.me"));
        assert!(!is_telegram_link("file:///t.me"));
        assert!(!is_telegram_link("not a link"));
    }

    #[test]
    fn links_from_the_command_line_keep_their_text() {
        // The links given to the application arrive as files
        for link in [
            "tg://resolve?domain=shop137_bot&startapp",
            "tg://join?invite=AbC137",
            "https://t.me/shop137_bot/app?startapp=137",
            "https://t.me/durov",
        ] {
            assert_eq!(
                from_command_line(&gio::File::for_commandline_arg(link)),
                link
            );
        }
    }
}
