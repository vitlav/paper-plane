//! The bridge between a Mini App and the application: the events the page
//! posts through `TelegramWebviewProxy.postEvent`, and the events the
//! application sends back to `Telegram.WebView.receiveEvent`.
//!
//! Everything the page posts is untrusted. An event is accepted only when
//! - it carries the token of the main frame (frames of other origins never
//!   see it: the script that holds it is injected into the main frame only),
//! - it is at most [`MAX_EVENT_LEN`] bytes long,
//! - it does not exceed [`MAX_EVENTS_PER_SECOND`],
//! - its type is in the allowlist below and its data has the expected shape.
//!
//! The events of features that are left out on purpose (phone number,
//! location, biometry, payments, reading the clipboard, the storages of the
//! device) are answered with a refusal, so that the page does not wait for an
//! answer that never comes. The replies are built with serde, never by
//! pasting strings into JavaScript.

use std::time::Duration;
use std::time::Instant;

use gtk::glib;
use serde::Deserialize;
use serde_json::json;
use serde_json::Value;

/// The longest event the page may post, in bytes.
pub(crate) const MAX_EVENT_LEN: usize = 32 * 1024;
/// How many events the page may post per second; the others are dropped.
pub(crate) const MAX_EVENTS_PER_SECOND: u32 = 60;
/// The name of the script message handler of the bridge.
pub(crate) const HANDLER_NAME: &str = "paperPlaneMiniApp";
/// The longest data a keyboard Mini App may send to its bot (Bot API limit).
pub(crate) const MAX_DATA_LEN: usize = 4096;

/// The script injected into the main frame: it defines the proxy that
/// `telegram-web-app.js` posts its events to.
pub(crate) fn injected_script(token: &str) -> String {
    let handler = serde_json::to_string(HANDLER_NAME).unwrap();
    let token = serde_json::to_string(token).unwrap();
    format!(
        r#"(function () {{
  "use strict";
  const handler = window.webkit.messageHandlers[{handler}];
  const token = {token};
  const proxy = Object.freeze({{
    postEvent: function (eventType, eventData) {{
      handler.postMessage(JSON.stringify([
        token,
        String(eventType),
        eventData === undefined || eventData === null ? null : String(eventData),
      ]));
    }},
  }});
  Object.defineProperty(window, "TelegramWebviewProxy", {{
    value: proxy, writable: false, configurable: false,
  }});
}})();"#
    )
}

/// A random token, from the random source of the kernel.
pub(crate) fn new_token() -> String {
    use std::io::Read;

    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .expect("Could not read /dev/urandom");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Lets through at most [`MAX_EVENTS_PER_SECOND`] events per second.
#[derive(Debug)]
pub(crate) struct RateLimiter {
    window_start: Instant,
    count: u32,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self {
            window_start: Instant::now(),
            count: 0,
        }
    }
}

impl RateLimiter {
    pub(crate) fn allow(&mut self, now: Instant) -> bool {
        if now.duration_since(self.window_start) >= Duration::from_secs(1) {
            self.window_start = now;
            self.count = 0;
        }
        self.count += 1;
        self.count <= MAX_EVENTS_PER_SECOND
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct MainButton {
    pub(crate) is_visible: bool,
    pub(crate) is_active: bool,
    pub(crate) is_progress_visible: bool,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PopupButtonKind {
    Default,
    Ok,
    Close,
    Cancel,
    Destructive,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PopupButton {
    pub(crate) id: String,
    pub(crate) kind: PopupButtonKind,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Popup {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) buttons: Vec<PopupButton>,
}

/// An event the page posted, once checked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Event {
    Ready,
    Expand,
    Close,
    RequestTheme,
    RequestViewport,
    SetupMainButton(MainButton),
    SetupBackButton {
        is_visible: bool,
    },
    SetupSettingsButton {
        is_visible: bool,
    },
    SetupClosingBehavior {
        need_confirmation: bool,
    },
    OpenLink {
        url: String,
    },
    OpenTgLink {
        path_full: String,
    },
    OpenPopup(Popup),
    DataSend {
        data: String,
    },
    SwitchInlineQuery {
        query: String,
        chat_types: Vec<String>,
    },
    RequestWriteAccess,
    InvokeCustomMethod {
        req_id: String,
        method: String,
        params: String,
    },
    RequestFileDownload {
        url: String,
        file_name: String,
    },
    /// A feature that is left out: the page gets this answer at once.
    Refused(Reply),
    /// A known event that changes nothing here (haptics, colors, gestures).
    Ignored,
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub(crate) enum Error {
    #[error("the event is {0} bytes long")]
    TooLong(usize),
    #[error("the event is not a [token, type, data] array")]
    Malformed,
    #[error("the token of the event is wrong")]
    WrongToken,
    #[error("unknown event {0}")]
    Unknown(String),
    #[error("invalid data of event {0}")]
    InvalidData(String),
}

/// An event for the page.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reply {
    pub(crate) event_type: &'static str,
    pub(crate) data: Value,
}

impl Reply {
    pub(crate) fn new(event_type: &'static str, data: Value) -> Self {
        Self { event_type, data }
    }

    /// The script that hands the event to the page.
    pub(crate) fn script(&self) -> String {
        format!(
            "window.Telegram && window.Telegram.WebView && \
             window.Telegram.WebView.receiveEvent({}, {});",
            serde_json::to_string(self.event_type).unwrap(),
            serde_json::to_string(&self.data).unwrap()
        )
    }
}

fn data<T: for<'de> Deserialize<'de>>(event_type: &str, data: &Option<String>) -> Result<T, Error> {
    let invalid = || Error::InvalidData(event_type.to_owned());
    let value: Value = match data {
        Some(text) => serde_json::from_str(text).map_err(|_| invalid())?,
        None => Value::Object(Default::default()),
    };
    serde_json::from_value(value).map_err(|_| invalid())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Visible {
    is_visible: bool,
}

#[derive(Deserialize)]
struct ReqId {
    req_id: String,
}

fn is_http_url(url: &str) -> bool {
    glib::Uri::parse(url, glib::UriFlags::NONE)
        .map(|uri| {
            matches!(uri.scheme().as_str(), "http" | "https")
                && uri.host().is_some_and(|host| !host.is_empty())
        })
        .unwrap_or(false)
}

fn popup(event_type: &str, raw: &Option<String>) -> Result<Popup, Error> {
    #[derive(Deserialize)]
    struct RawButton {
        #[serde(default)]
        id: String,
        #[serde(default, rename = "type")]
        kind: Option<String>,
        #[serde(default)]
        text: String,
    }
    #[derive(Deserialize)]
    struct RawPopup {
        #[serde(default)]
        title: String,
        message: String,
        buttons: Vec<RawButton>,
    }

    let invalid = || Error::InvalidData(event_type.to_owned());
    let raw: RawPopup = data(event_type, raw)?;
    // The limits of the Telegram clients
    if raw.title.chars().count() > 64
        || raw.message.is_empty()
        || raw.message.chars().count() > 256
        || raw.buttons.is_empty()
        || raw.buttons.len() > 3
    {
        return Err(invalid());
    }

    let buttons = raw
        .buttons
        .into_iter()
        .map(|button| {
            let kind = match button.kind.as_deref().unwrap_or("default") {
                "default" => PopupButtonKind::Default,
                "ok" => PopupButtonKind::Ok,
                "close" => PopupButtonKind::Close,
                "cancel" => PopupButtonKind::Cancel,
                "destructive" => PopupButtonKind::Destructive,
                _ => return Err(invalid()),
            };
            let needs_text = matches!(
                kind,
                PopupButtonKind::Default | PopupButtonKind::Destructive
            );
            if button.id.chars().count() > 64
                || (needs_text && (button.text.is_empty() || button.text.chars().count() > 64))
            {
                return Err(invalid());
            }
            Ok(PopupButton {
                id: button.id,
                kind,
                text: button.text,
            })
        })
        .collect::<Result<_, _>>()?;

    Ok(Popup {
        title: raw.title,
        message: raw.message,
        buttons,
    })
}

/// Checks an event the page posted: `raw` is the JSON array
/// `[token, eventType, eventData]` of the injected script.
pub(crate) fn parse(raw: &str, token: &str) -> Result<Event, Error> {
    if raw.len() > MAX_EVENT_LEN {
        return Err(Error::TooLong(raw.len()));
    }
    let (event_token, event_type, event_data): (String, String, Option<String>) =
        serde_json::from_str(raw).map_err(|_| Error::Malformed)?;
    if event_token != token {
        return Err(Error::WrongToken);
    }

    let t = event_type.as_str();
    let invalid = || Error::InvalidData(event_type.clone());
    let req_id = || data::<ReqId>(t, &event_data).map(|r| r.req_id);

    let event = match t {
        "web_app_ready" => Event::Ready,
        "web_app_expand" => Event::Expand,
        "web_app_close" => Event::Close,
        "web_app_request_theme" => Event::RequestTheme,
        "web_app_request_viewport" => Event::RequestViewport,
        "web_app_setup_main_button" => Event::SetupMainButton(data(t, &event_data)?),
        "web_app_setup_back_button" => Event::SetupBackButton {
            is_visible: data::<Visible>(t, &event_data)?.is_visible,
        },
        "web_app_setup_settings_button" => Event::SetupSettingsButton {
            is_visible: data::<Visible>(t, &event_data)?.is_visible,
        },
        "web_app_setup_closing_behavior" => {
            #[derive(Deserialize, Default)]
            #[serde(default)]
            struct Closing {
                need_confirmation: bool,
            }
            Event::SetupClosingBehavior {
                need_confirmation: data::<Closing>(t, &event_data)?.need_confirmation,
            }
        }
        "web_app_open_link" => {
            #[derive(Deserialize)]
            struct Link {
                url: String,
            }
            let url = data::<Link>(t, &event_data)?.url;
            if !is_http_url(&url) {
                return Err(invalid());
            }
            Event::OpenLink { url }
        }
        "web_app_open_tg_link" => {
            #[derive(Deserialize)]
            struct Link {
                path_full: String,
            }
            let path_full = data::<Link>(t, &event_data)?.path_full;
            if !path_full.starts_with('/') || path_full.starts_with("//") {
                return Err(invalid());
            }
            Event::OpenTgLink { path_full }
        }
        "web_app_open_popup" => Event::OpenPopup(popup(t, &event_data)?),
        "web_app_data_send" => {
            #[derive(Deserialize)]
            struct Data {
                data: String,
            }
            let data = data::<Data>(t, &event_data)?.data;
            if data.is_empty() || data.len() > MAX_DATA_LEN {
                return Err(invalid());
            }
            Event::DataSend { data }
        }
        "web_app_switch_inline_query" => {
            #[derive(Deserialize)]
            struct Query {
                #[serde(default)]
                query: String,
                #[serde(default)]
                chat_types: Vec<String>,
            }
            let query: Query = data(t, &event_data)?;
            if query.query.chars().count() > 256 {
                return Err(invalid());
            }
            Event::SwitchInlineQuery {
                query: query.query,
                chat_types: query.chat_types,
            }
        }
        "web_app_request_write_access" => Event::RequestWriteAccess,
        "web_app_invoke_custom_method" => {
            #[derive(Deserialize)]
            struct Invoke {
                req_id: String,
                method: String,
                #[serde(default)]
                params: Value,
            }
            let invoke: Invoke = data(t, &event_data)?;
            if invoke.method.is_empty() || invoke.method.len() > 128 {
                return Err(invalid());
            }
            Event::InvokeCustomMethod {
                req_id: invoke.req_id,
                method: invoke.method,
                params: invoke.params.to_string(),
            }
        }
        "web_app_request_file_download" => {
            #[derive(Deserialize)]
            struct Download {
                url: String,
                file_name: String,
            }
            let download: Download = data(t, &event_data)?;
            if !download.url.starts_with("https://")
                || !is_http_url(&download.url)
                || download.file_name.is_empty()
            {
                return Err(invalid());
            }
            Event::RequestFileDownload {
                url: download.url,
                file_name: download.file_name,
            }
        }

        // Left out on purpose: answered with a refusal.
        "web_app_request_phone" => Event::Refused(Reply::new(
            "phone_requested",
            json!({ "status": "cancelled" }),
        )),
        "web_app_read_text_from_clipboard" => Event::Refused(Reply::new(
            "clipboard_text_received",
            json!({ "req_id": req_id()? }),
        )),
        "web_app_open_invoice" => {
            #[derive(Deserialize)]
            struct Invoice {
                slug: String,
            }
            Event::Refused(Reply::new(
                "invoice_closed",
                json!({ "slug": data::<Invoice>(t, &event_data)?.slug, "status": "cancelled" }),
            ))
        }
        "web_app_biometry_get_info" | "web_app_biometry_request_access" => Event::Refused(
            Reply::new("biometry_info_received", json!({ "available": false })),
        ),
        "web_app_biometry_request_auth" => Event::Refused(Reply::new(
            "biometry_auth_requested",
            json!({ "status": "failed" }),
        )),
        "web_app_check_location" => Event::Refused(Reply::new(
            "location_checked",
            json!({ "available": false }),
        )),
        "web_app_request_location" => Event::Refused(Reply::new(
            "location_requested",
            json!({ "available": false }),
        )),
        "web_app_open_scan_qr_popup" => {
            Event::Refused(Reply::new("scan_qr_popup_closed", json!({})))
        }
        "web_app_request_emoji_status_access" => Event::Refused(Reply::new(
            "emoji_status_access_requested",
            json!({ "status": "cancelled" }),
        )),
        "web_app_set_emoji_status" => Event::Refused(Reply::new(
            "emoji_status_failed",
            json!({ "error": "UNSUPPORTED" }),
        )),
        "web_app_check_home_screen" => Event::Refused(Reply::new(
            "home_screen_checked",
            json!({ "status": "unsupported" }),
        )),
        "web_app_device_storage_save_key"
        | "web_app_device_storage_get_key"
        | "web_app_device_storage_clear" => Event::Refused(Reply::new(
            "device_storage_failed",
            json!({ "req_id": req_id()?, "error": "UNSUPPORTED" }),
        )),
        "web_app_secure_storage_save_key"
        | "web_app_secure_storage_get_key"
        | "web_app_secure_storage_restore_key"
        | "web_app_secure_storage_clear" => Event::Refused(Reply::new(
            "secure_storage_failed",
            json!({ "req_id": req_id()?, "error": "UNSUPPORTED" }),
        )),
        "web_app_request_safe_area" => Event::Refused(Reply::new(
            "safe_area_changed",
            json!({ "top": 0, "bottom": 0, "left": 0, "right": 0 }),
        )),
        "web_app_request_content_safe_area" => Event::Refused(Reply::new(
            "content_safe_area_changed",
            json!({ "top": 0, "bottom": 0, "left": 0, "right": 0 }),
        )),

        // Known, but nothing to do here.
        "web_app_trigger_haptic_feedback"
        | "web_app_set_header_color"
        | "web_app_set_background_color"
        | "web_app_set_bottom_bar_color"
        | "web_app_setup_secondary_button"
        | "web_app_setup_swipe_behavior"
        | "web_app_request_fullscreen"
        | "web_app_exit_fullscreen"
        | "web_app_toggle_orientation_lock"
        | "web_app_add_to_home_screen"
        | "web_app_close_scan_qr_popup"
        | "web_app_hide_keyboard"
        | "web_app_start_accelerometer"
        | "web_app_stop_accelerometer"
        | "web_app_start_device_orientation"
        | "web_app_stop_device_orientation"
        | "web_app_start_gyroscope"
        | "web_app_stop_gyroscope"
        | "web_app_open_location_settings"
        | "web_app_biometry_open_settings"
        | "web_app_biometry_update_token"
        | "iframe_ready"
        | "iframe_will_reload" => Event::Ignored,

        _ => return Err(Error::Unknown(event_type)),
    };
    Ok(event)
}

/// The colors of the page, as the theme parameters of Telegram.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Theme {
    pub(crate) background: u32,
    pub(crate) secondary_background: u32,
    pub(crate) header_background: u32,
    pub(crate) section_background: u32,
    pub(crate) section_separator: u32,
    pub(crate) text: u32,
    pub(crate) accent_text: u32,
    pub(crate) subtitle_text: u32,
    pub(crate) destructive_text: u32,
    pub(crate) hint: u32,
    pub(crate) button: u32,
    pub(crate) button_text: u32,
}

impl Theme {
    /// The colors of libadwaita, with the accent color of the system.
    pub(crate) fn adwaita(dark: bool, accent: u32, accent_text: u32) -> Self {
        if dark {
            Self {
                background: 0x222226,
                secondary_background: 0x1d1d20,
                header_background: 0x2e2e32,
                section_background: 0x2e2e32,
                section_separator: 0x3a3a3e,
                text: 0xffffff,
                accent_text,
                subtitle_text: 0x9a9996,
                destructive_text: 0xff7b63,
                hint: 0x9a9996,
                button: accent,
                button_text: 0xffffff,
            }
        } else {
            Self {
                background: 0xffffff,
                secondary_background: 0xfafafb,
                header_background: 0xffffff,
                section_background: 0xffffff,
                section_separator: 0xdedede,
                text: 0x2e2e32,
                accent_text,
                subtitle_text: 0x77767b,
                destructive_text: 0xc01c28,
                hint: 0x77767b,
                button: accent,
                button_text: 0xffffff,
            }
        }
    }

    pub(crate) fn tdlib(&self) -> tdlib::types::ThemeParameters {
        let c = |color: u32| color as i32;
        tdlib::types::ThemeParameters {
            background_color: c(self.background),
            secondary_background_color: c(self.secondary_background),
            header_background_color: c(self.header_background),
            bottom_bar_background_color: c(self.secondary_background),
            section_background_color: c(self.section_background),
            section_separator_color: c(self.section_separator),
            text_color: c(self.text),
            accent_text_color: c(self.accent_text),
            section_header_text_color: c(self.accent_text),
            subtitle_text_color: c(self.subtitle_text),
            destructive_text_color: c(self.destructive_text),
            hint_color: c(self.hint),
            link_color: c(self.accent_text),
            button_color: c(self.button),
            button_text_color: c(self.button_text),
        }
    }

    /// The `theme_changed` event.
    pub(crate) fn reply(&self) -> Reply {
        let c = |color: u32| format!("#{:06x}", color & 0xffffff);
        Reply::new(
            "theme_changed",
            json!({ "theme_params": {
                "bg_color": c(self.background),
                "secondary_bg_color": c(self.secondary_background),
                "header_bg_color": c(self.header_background),
                "bottom_bar_bg_color": c(self.secondary_background),
                "section_bg_color": c(self.section_background),
                "section_separator_color": c(self.section_separator),
                "text_color": c(self.text),
                "accent_text_color": c(self.accent_text),
                "section_header_text_color": c(self.accent_text),
                "subtitle_text_color": c(self.subtitle_text),
                "destructive_text_color": c(self.destructive_text),
                "hint_color": c(self.hint),
                "link_color": c(self.accent_text),
                "button_color": c(self.button),
                "button_text_color": c(self.button_text),
            }}),
        )
    }
}

/// The `viewport_changed` event.
pub(crate) fn viewport_reply(height: i32) -> Reply {
    Reply::new(
        "viewport_changed",
        json!({ "height": height, "is_expanded": true, "is_state_stable": true }),
    )
}

/// Whether `uri` is an https URI of the origin of `origin_uri`: the same
/// scheme, host and port.
pub(crate) fn same_origin(origin_uri: &str, uri: &str) -> bool {
    let parse = |text: &str| glib::Uri::parse(text, glib::UriFlags::NONE).ok();
    let (Some(a), Some(b)) = (parse(origin_uri), parse(uri)) else {
        return false;
    };
    a.scheme() == "https"
        && b.scheme() == "https"
        && a.host().map(|h| h.to_ascii_lowercase()) == b.host().map(|h| h.to_ascii_lowercase())
        && a.port() == b.port()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event_type: &str, data: Option<&str>) -> String {
        serde_json::to_string(&("t0k", event_type, data)).unwrap()
    }

    #[test]
    fn events_need_the_token() {
        assert_eq!(
            parse(&event("web_app_ready", None), "t0k"),
            Ok(Event::Ready)
        );
        assert_eq!(
            parse(&event("web_app_ready", None), "other"),
            Err(Error::WrongToken)
        );
        assert_eq!(parse("{\"a\": 1}", "t0k"), Err(Error::Malformed));
        assert_eq!(parse("not json", "t0k"), Err(Error::Malformed));
    }

    #[test]
    fn long_events_are_refused() {
        let long = "x".repeat(MAX_EVENT_LEN);
        let raw = event("web_app_data_send", Some(&long));
        assert!(matches!(parse(&raw, "t0k"), Err(Error::TooLong(_))));
    }

    #[test]
    fn unknown_events_are_refused() {
        assert_eq!(
            parse(&event("web_app_steal_cookies", None), "t0k"),
            Err(Error::Unknown("web_app_steal_cookies".into()))
        );
    }

    #[test]
    fn left_out_features_are_refused() {
        let Ok(Event::Refused(reply)) = parse(&event("web_app_request_phone", None), "t0k") else {
            panic!()
        };
        assert_eq!(reply.event_type, "phone_requested");
        assert_eq!(reply.data["status"], "cancelled");

        let Ok(Event::Refused(reply)) = parse(
            &event(
                "web_app_read_text_from_clipboard",
                Some(r#"{"req_id":"7"}"#),
            ),
            "t0k",
        ) else {
            panic!()
        };
        assert_eq!(reply.data, json!({ "req_id": "7" }), "no text: refused");

        assert!(matches!(
            parse(
                &event("web_app_open_invoice", Some(r#"{"slug":"s"}"#)),
                "t0k"
            ),
            Ok(Event::Refused(_))
        ));
        assert!(matches!(
            parse(&event("web_app_request_location", None), "t0k"),
            Ok(Event::Refused(_))
        ));
    }

    #[test]
    fn links_must_be_web_links() {
        assert_eq!(
            parse(
                &event("web_app_open_link", Some(r#"{"url":"https://a.org/x"}"#)),
                "t0k"
            ),
            Ok(Event::OpenLink {
                url: "https://a.org/x".into()
            })
        );
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "tg://resolve",
            "https://",
        ] {
            let data = serde_json::to_string(&json!({ "url": url })).unwrap();
            assert!(
                parse(&event("web_app_open_link", Some(&data)), "t0k").is_err(),
                "{url}"
            );
        }
        assert!(parse(
            &event(
                "web_app_open_tg_link",
                Some(r#"{"path_full":"//evil.org"}"#)
            ),
            "t0k"
        )
        .is_err());
        assert!(parse(
            &event(
                "web_app_request_file_download",
                Some(r#"{"url":"http://a.org/f","file_name":"f"}"#)
            ),
            "t0k"
        )
        .is_err());
    }

    #[test]
    fn popups_are_checked() {
        let ok = r#"{"title":"T","message":"M","buttons":[{"id":"a","type":"ok"},{"id":"b","type":"destructive","text":"Delete"}]}"#;
        let Ok(Event::OpenPopup(popup)) = parse(&event("web_app_open_popup", Some(ok)), "t0k")
        else {
            panic!()
        };
        assert_eq!(popup.buttons.len(), 2);
        assert_eq!(popup.buttons[1].kind, PopupButtonKind::Destructive);

        for bad in [
            r#"{"message":"","buttons":[{"id":"a","type":"ok"}]}"#,
            r#"{"message":"M","buttons":[]}"#,
            r#"{"message":"M","buttons":[{"id":"a","type":"default"}]}"#,
            r#"{"message":"M","buttons":[{"id":"a","type":"evil"}]}"#,
            r#"{"message":"M","buttons":[{"type":"ok"},{"type":"ok"},{"type":"ok"},{"type":"ok"}]}"#,
        ] {
            assert!(
                parse(&event("web_app_open_popup", Some(bad)), "t0k").is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn data_is_limited() {
        let data = serde_json::to_string(&json!({ "data": "x".repeat(MAX_DATA_LEN + 1) })).unwrap();
        assert!(parse(&event("web_app_data_send", Some(&data)), "t0k").is_err());
        assert_eq!(
            parse(
                &event("web_app_data_send", Some(r#"{"data":"137"}"#)),
                "t0k"
            ),
            Ok(Event::DataSend { data: "137".into() })
        );
    }

    #[test]
    fn rate_is_limited() {
        let mut limiter = RateLimiter::default();
        let start = Instant::now();
        for _ in 0..MAX_EVENTS_PER_SECOND {
            assert!(limiter.allow(start));
        }
        assert!(!limiter.allow(start));
        assert!(limiter.allow(start + Duration::from_secs(1)));
    }

    #[test]
    fn replies_are_json() {
        let reply = Reply::new("popup_closed", json!({ "button_id": "\");alert(1);(\"" }));
        assert_eq!(
            reply.script(),
            "window.Telegram && window.Telegram.WebView && \
             window.Telegram.WebView.receiveEvent(\"popup_closed\", \
             {\"button_id\":\"\\\");alert(1);(\\\"\"});"
        );
        assert_eq!(
            Theme::adwaita(false, 0x3584e4, 0x1c71d8).reply().data["theme_params"]["button_color"],
            "#3584e4"
        );
    }

    #[test]
    fn origins() {
        assert!(same_origin("https://a.org/app?x=1", "https://A.org/other"));
        assert!(!same_origin("https://a.org/", "https://b.a.org/"));
        assert!(!same_origin("https://a.org/", "http://a.org/"));
        assert!(!same_origin("https://a.org/", "https://a.org:8443/"));
    }

    #[test]
    fn tokens_are_random() {
        let token = new_token();
        assert_eq!(token.len(), 32);
        assert_ne!(token, new_token());
        assert!(injected_script(&token).contains(&format!("\"{token}\"")));
    }
}
