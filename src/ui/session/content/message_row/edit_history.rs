//! The dialog with the versions of an edited message, as kept by the message
//! archive.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use crate::model;
use crate::utils;

/// The text of a version: its text or caption, or what it is when it has
/// none (e.g. a photo without a caption).
pub(crate) fn version_text(content: &tdlib::enums::MessageContent) -> String {
    let text = model::message_content_text(content);
    if text.is_empty() {
        gettext("Media without text")
    } else {
        text
    }
}

/// When a version became the content of its message, with the date.
fn version_time(since: i64) -> String {
    glib::DateTime::from_unix_utc(since)
        .and_then(|t| t.to_local())
        // Translators: This is a date and time representation, without
        // seconds. You can use this site to learn more: https://www.strfti.me/
        .and_then(|t| t.format(&gettext("%x %l:%M %p")))
        .map(Into::into)
        .unwrap_or_default()
}

/// The dialog listing `versions`, from the oldest to the current one.
pub(crate) fn dialog(versions: &[model::MessageVersion]) -> adw::Dialog {
    let content: gtk::Widget = if versions.len() < 2 {
        adw::StatusPage::builder()
            .icon_name("document-edit-symbolic")
            .title(gettext("No Previous Versions"))
            .description(gettext(
                "The message was edited before Paper Plane kept a copy of it, or keeping deleted messages and edits is turned off in the preferences.",
            ))
            .build()
            .upcast()
    } else {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let last = versions.len() - 1;
        for (index, version) in versions.iter().enumerate() {
            let row = adw::ActionRow::builder()
                .title(utils::escape(&version_text(&version.content)))
                .subtitle(if index == last {
                    utils::freplace(
                        gettext("Current version, {time}"),
                        &[("time", &version_time(version.since))],
                    )
                } else {
                    version_time(version.since)
                })
                .title_selectable(true)
                .use_markup(true)
                .build();
            list.append(&row);
        }

        let clamp = adw::Clamp::builder()
            .child(&list)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&clamp)
            .build()
            .upcast()
    };

    let toolbar_view = adw::ToolbarView::builder().content(&content).build();
    toolbar_view.add_top_bar(&adw::HeaderBar::new());

    adw::Dialog::builder()
        .title(gettext("Edit History"))
        .content_width(420)
        .content_height(480)
        .child(&toolbar_view)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_support::*;

    #[test]
    fn versions_show_their_text_or_caption() {
        assert_eq!(version_text(&text("137")), "137");
        assert_eq!(version_text(&photo("caption")), "caption");
        assert_eq!(version_text(&photo("")), gettext("Media without text"));
    }
}
