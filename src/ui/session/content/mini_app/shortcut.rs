//! Shortcuts of Mini Apps among the applications of the desktop.
//!
//! A shortcut runs the application with the link of the main Mini App of the
//! bot (`tg://resolve?domain=bot&startapp`), which opens in a window of its
//! own. The shortcut is installed through the `DynamicLauncher` portal: the
//! desktop asks the user, who can change the name. Outside of Flatpak, a
//! desktop without the portal gets a desktop file written by the application.

use std::path::Path;
use std::path::PathBuf;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::config;
use crate::model;
use crate::strings;

const PORTAL_BUS_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const LAUNCHER_INTERFACE: &str = "org.freedesktop.portal.DynamicLauncher";
const BINARY: &str = "paper-plane";

/// The link a shortcut opens, for a valid username of a bot.
pub(crate) fn link(username: &str) -> Option<String> {
    let valid = (1..=64).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    valid.then(|| format!("tg://resolve?domain={username}&startapp"))
}

/// The name of the desktop file of a shortcut. The portal wants the ID of
/// the application as its prefix.
pub(crate) fn desktop_file_id(username: &str) -> String {
    format!("{}.MiniApp.{username}.desktop", config::APP_ID)
}

/// A name for a desktop file: one line, without control characters.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The desktop entry of a shortcut. The portal sets the name and the icon
/// itself, and runs the Exec line in the sandbox of a Flatpak.
pub(crate) fn desktop_entry(
    link: &str,
    sandboxed: bool,
    name_and_icon: Option<(&str, &Path)>,
) -> String {
    let mut entry = String::from("[Desktop Entry]\nType=Application\n");
    if let Some((name, icon)) = name_and_icon {
        entry.push_str(&format!("Name={}\n", one_line(name)));
        entry.push_str(&format!("Icon={}\n", icon.display()));
    }
    // The link has `?` and `&`, which the Exec line wants quoted
    entry.push_str(&format!("Exec={BINARY} \"{link}\"\n"));
    if !sandboxed {
        // The desktop removes the shortcut once the application is gone
        entry.push_str(&format!("TryExec={BINARY}\n"));
    }
    entry.push_str("Terminal=false\nCategories=Network;Chat;\nStartupNotify=true\n");
    entry
}

fn is_sandboxed() -> bool {
    Path::new("/.flatpak-info").exists()
}

/// The icon of the shortcut: the photo of the bot (a small JPEG), or the icon
/// of the application.
async fn icon(bot: &model::User) -> Option<(glib::Bytes, &'static str)> {
    if let Some(avatar) = bot.avatar() {
        if let Ok(file) = bot.session_().download_file(avatar.0.id).await {
            if let Ok(bytes) = std::fs::read(&file.local.path) {
                return Some((glib::Bytes::from_owned(bytes), "jpg"));
            }
        }
    }

    let display = gtk::gdk::Display::default()?;
    let icon = gtk::IconTheme::for_display(&display).lookup_icon(
        config::APP_ID,
        &[],
        256,
        1,
        gtk::TextDirection::None,
        gtk::IconLookupFlags::empty(),
    );
    let (bytes, _) = icon.file()?.load_bytes_future().await.ok()?;
    Some((bytes, "svg"))
}

/// Adds the main Mini App of `bot` to the applications of the desktop.
/// Returns whether it was added: the user may cancel it.
pub(crate) async fn install(bot: &model::User) -> Result<bool, String> {
    let username = bot.username();
    let link = link(&username).ok_or("the bot has no username")?;
    let name = strings::user_display_name(bot, true);
    let (icon, extension) = icon(bot).await.ok_or("no icon")?;
    let id = desktop_file_id(&username);
    let sandboxed = is_sandboxed();

    match install_with_portal(&name, &icon, &id, &desktop_entry(&link, sandboxed, None)).await {
        Ok(installed) => Ok(installed),
        Err(e) if !sandboxed => {
            log::info!("No launcher portal ({e}), writing the desktop file");
            install_by_hand(&name, &icon, extension, &id, &link).map(|()| true)
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Asks the portal to install the launcher; the desktop shows its own dialog.
async fn install_with_portal(
    name: &str,
    icon: &glib::Bytes,
    id: &str,
    entry: &str,
) -> Result<bool, glib::Error> {
    let connection = gio::bus_get_future(gio::BusType::Session).await?;

    // The handle of the request is known before the call, so that its
    // response cannot come before the subscription
    let token = format!("papl{}", super::bridge::new_token());
    let sender = connection
        .unique_name()
        .map(|name| name.trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let handle = format!("{PORTAL_PATH}/request/{sender}/{token}");

    let (sender, receiver) = async_channel::bounded::<glib::Variant>(1);
    #[allow(deprecated)]
    let subscription = connection.signal_subscribe(
        Some(PORTAL_BUS_NAME),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&handle),
        None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, parameters| {
            let _ = sender.try_send(parameters.clone());
        },
    );

    let options = glib::VariantDict::new(None);
    options.insert("handle_token", &token);
    options.insert("modal", true);
    options.insert("editable_name", true);
    let icon = gio::BytesIcon::new(icon)
        .serialize()
        .ok_or_else(|| glib::Error::new(gio::IOErrorEnum::InvalidData, "the icon"))?;
    let parameters = glib::Variant::tuple_from_iter([
        "".to_variant(),
        name.to_variant(),
        glib::Variant::from_variant(&icon),
        options.end(),
    ]);

    let result = async {
        connection
            .call_future(
                Some(PORTAL_BUS_NAME),
                PORTAL_PATH,
                LAUNCHER_INTERFACE,
                "PrepareInstall",
                Some(&parameters),
                Some(glib::VariantTy::new("(o)").unwrap()),
                gio::DBusCallFlags::NONE,
                -1,
            )
            .await?;
        let response = receiver
            .recv()
            .await
            .map_err(|_| glib::Error::new(gio::IOErrorEnum::Cancelled, "no response"))?;
        let (code, results) = response
            .get::<(u32, glib::VariantDict)>()
            .ok_or_else(|| glib::Error::new(gio::IOErrorEnum::InvalidData, "the response"))?;
        if code != 0 {
            return Ok(None);
        }
        let token = results
            .lookup::<String>("token")
            .ok()
            .flatten()
            .ok_or_else(|| glib::Error::new(gio::IOErrorEnum::InvalidData, "no token"))?;
        Ok::<_, glib::Error>(Some(token))
    }
    .await;
    #[allow(deprecated)]
    connection.signal_unsubscribe(subscription);
    let Some(token) = result? else {
        return Ok(false);
    };

    let parameters = glib::Variant::tuple_from_iter([
        token.to_variant(),
        id.to_variant(),
        entry.to_variant(),
        glib::VariantDict::new(None).end(),
    ]);
    connection
        .call_future(
            Some(PORTAL_BUS_NAME),
            PORTAL_PATH,
            LAUNCHER_INTERFACE,
            "Install",
            Some(&parameters),
            None,
            gio::DBusCallFlags::NONE,
            -1,
        )
        .await?;
    Ok(true)
}

/// Writes the desktop file and its icon, where the portal is missing.
fn install_by_hand(
    name: &str,
    icon: &glib::Bytes,
    extension: &str,
    id: &str,
    link: &str,
) -> Result<(), String> {
    let data_dir = glib::user_data_dir();
    let icon_dir = data_dir.join("paper-plane").join("mini-app-icons");
    let icon_path: PathBuf =
        icon_dir.join(format!("{}.{extension}", id.trim_end_matches(".desktop")));
    let applications = data_dir.join("applications");

    std::fs::create_dir_all(&icon_dir)
        .and_then(|()| std::fs::write(&icon_path, icon))
        .and_then(|()| std::fs::create_dir_all(&applications))
        .and_then(|()| {
            std::fs::write(
                applications.join(id),
                desktop_entry(link, false, Some((name, &icon_path))),
            )
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_need_a_username() {
        assert_eq!(
            link("shop137_bot").as_deref(),
            Some("tg://resolve?domain=shop137_bot&startapp")
        );
        assert_eq!(link(""), None);
        assert_eq!(link("shop bot"), None);
        assert_eq!(link("shop\"; rm -rf ~"), None);
        assert_eq!(link(&"a".repeat(65)), None);
    }

    #[test]
    fn desktop_files_are_named_after_the_application() {
        assert_eq!(
            desktop_file_id("shop137_bot"),
            format!("{}.MiniApp.shop137_bot.desktop", config::APP_ID)
        );
    }

    #[test]
    fn desktop_entries() {
        let link = link("shop137_bot").unwrap();

        // The portal names the shortcut, and runs it in the sandbox
        let entry = desktop_entry(&link, true, None);
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(entry.contains("\nExec=paper-plane \"tg://resolve?domain=shop137_bot&startapp\"\n"));
        assert!(!entry.contains("Name="));
        assert!(!entry.contains("TryExec="));

        // By hand, the name is one line
        let entry = desktop_entry(
            &link,
            false,
            Some(("Shop\n137\u{7}", Path::new("/icons/shop.jpg"))),
        );
        assert!(entry.contains("\nName=Shop 137\n"));
        assert!(entry.contains("\nIcon=/icons/shop.jpg\n"));
        assert!(entry.contains("\nTryExec=paper-plane\n"));
    }
}
