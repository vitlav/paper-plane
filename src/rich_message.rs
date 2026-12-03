//! Rendering of rich messages (`messageRichMessage`).
//!
//! A rich message is made of the blocks of an instant view (paragraphs,
//! headings, lists, quotes, tables, code, media, ...). They are rendered
//! into the Pango markup of the message label, or into plain text for the
//! chat list, notifications and replies. Media blocks are named rather than
//! shown.

use gettextrs::gettext;
use tdlib::enums::PageBlock;
use tdlib::enums::RichText;
use tdlib::types;

use crate::utils::escape;

/// Indentation of nested list items.
const INDENT: &str = "    ";
/// Prefix of each line of a block quote.
const QUOTE_PREFIX: &str = "┃ ";

/// Renders a rich message into Pango markup.
pub(crate) fn markup(message: &types::RichMessage) -> String {
    let mut output = Renderer { markup: true }.blocks(&message.blocks, "\n\n");
    if !message.is_full {
        output.push('…');
    }
    output
}

/// Renders a rich message into plain text, with its blocks on separate
/// lines.
pub(crate) fn plain_text(message: &types::RichMessage) -> String {
    Renderer { markup: false }.blocks(&message.blocks, "\n")
}

struct Renderer {
    markup: bool,
}

impl Renderer {
    /// Wraps `inner` in a markup tag, or returns it as is for plain text.
    fn tag(&self, open: &str, close: &str, inner: String) -> String {
        if self.markup && !inner.is_empty() {
            format!("{open}{inner}{close}")
        } else {
            inner
        }
    }

    fn text(&self, text: &str) -> String {
        if self.markup {
            escape(text)
        } else {
            text.to_owned()
        }
    }

    fn link(&self, url: &str, inner: String) -> String {
        if url.is_empty() {
            inner
        } else {
            self.tag(&format!("<a href=\"{}\">", escape(url)), "</a>", inner)
        }
    }

    fn dim(&self, inner: String) -> String {
        self.tag("<span alpha=\"60%\">", "</span>", inner)
    }

    fn rich_text(&self, text: &RichText) -> String {
        match text {
            RichText::Plain(data) => self.text(&data.text),
            RichText::Bold(data) => self.tag("<b>", "</b>", self.rich_text(&data.text)),
            RichText::Italic(data) => self.tag("<i>", "</i>", self.rich_text(&data.text)),
            RichText::Underline(data) => self.tag("<u>", "</u>", self.rich_text(&data.text)),
            RichText::Strikethrough(data) => self.tag("<s>", "</s>", self.rich_text(&data.text)),
            RichText::Spoiler(data) => self.rich_text(&data.text),
            RichText::Subscript(data) => self.tag("<sub>", "</sub>", self.rich_text(&data.text)),
            RichText::Superscript(data) => self.tag("<sup>", "</sup>", self.rich_text(&data.text)),
            RichText::Marked(data) => self.tag(
                "<span background=\"#f8e45c\" bgalpha=\"40%\">",
                "</span>",
                self.rich_text(&data.text),
            ),
            RichText::DateTime(data) => self.rich_text(&data.text),
            RichText::Mention(data) => self.link(
                &format!("https://t.me/{}", data.username),
                self.rich_text(&data.text),
            ),
            RichText::Hashtag(data) => self.rich_text(&data.text),
            RichText::Cashtag(data) => self.rich_text(&data.text),
            RichText::BankCardNumber(data) => self.rich_text(&data.text),
            RichText::TonAddress(data) => self.rich_text(&data.text),
            RichText::BotCommand(data) => self.rich_text(&data.text),
            RichText::Fixed(data) => self.tag("<tt>", "</tt>", self.rich_text(&data.text)),
            RichText::MentionName(data) => self.rich_text(&data.text),
            RichText::Url(data) => self.link(&data.url, self.rich_text(&data.text)),
            RichText::EmailAddress(data) => self.link(
                &format!("mailto:{}", data.email_address),
                self.rich_text(&data.text),
            ),
            RichText::PhoneNumber(data) => self.link(
                &format!("tel:{}", data.phone_number),
                self.rich_text(&data.text),
            ),
            RichText::CustomEmoji(data) => self.text(&data.alternative_text),
            RichText::Icon(_) => String::new(),
            RichText::MathematicalExpression(data) => {
                self.tag("<tt>", "</tt>", self.text(&data.expression))
            }
            RichText::Button(data) => self.button(&data.button),
            RichText::Diff(data) => {
                let old = self.rich_text(&data.old_text);
                let new = self.rich_text(&data.text);
                if self.markup {
                    format!("{} {new}", self.tag("<s>", "</s>", old))
                } else {
                    new
                }
            }
            RichText::Reference(data) => self.rich_text(&data.text),
            RichText::ReferenceLink(data) => self.link(&data.url, self.rich_text(&data.text)),
            RichText::Anchor(_) => String::new(),
            RichText::AnchorLink(data) => self.link(&data.url, self.rich_text(&data.text)),
            RichText::RichTexts(data) => data.texts.iter().map(|t| self.rich_text(t)).collect(),
        }
    }

    fn button(&self, button: &types::InlineButton) -> String {
        let text = self.rich_text(&button.text);
        let url = match &button.r#type {
            tdlib::enums::InlineKeyboardButtonType::Url(data) => data.url.as_str(),
            _ => "",
        };
        format!("[ {} ]", self.link(url, text))
    }

    /// Renders blocks, joined by `separator`; empty blocks are skipped.
    fn blocks(&self, blocks: &[PageBlock], separator: &str) -> String {
        blocks
            .iter()
            .map(|block| self.block(block))
            .filter(|block| !block.is_empty())
            .collect::<Vec<_>>()
            .join(separator)
    }

    fn heading(&self, size: i32, text: &RichText) -> String {
        let text = self.rich_text(text);
        let size = match size {
            ..=1 => "x-large",
            2 => "large",
            _ => "medium",
        };
        self.tag(
            &format!("<span size=\"{size}\" weight=\"bold\">"),
            "</span>",
            text,
        )
    }

    fn block(&self, block: &PageBlock) -> String {
        match block {
            PageBlock::Title(data) => self.heading(1, &data.title),
            PageBlock::Subtitle(data) => self.heading(2, &data.subtitle),
            PageBlock::AuthorDate(data) => self.dim(self.rich_text(&data.author)),
            PageBlock::Header(data) => self.heading(1, &data.header),
            PageBlock::Subheader(data) => self.heading(2, &data.subheader),
            PageBlock::SectionHeading(data) => self.heading(data.size, &data.text),
            PageBlock::Kicker(data) => self.dim(self.rich_text(&data.kicker)),
            PageBlock::Paragraph(data) => self.rich_text(&data.text),
            PageBlock::Preformatted(data) => self.tag("<tt>", "</tt>", self.rich_text(&data.text)),
            PageBlock::Footer(data) => self.dim(self.rich_text(&data.footer)),
            PageBlock::Thinking(data) => {
                self.dim(self.tag("<i>", "</i>", self.rich_text(&data.text)))
            }
            PageBlock::Divider => self.dim("───────────".to_owned()),
            PageBlock::MathematicalExpression(data) => {
                self.tag("<tt>", "</tt>", self.text(&data.expression))
            }
            PageBlock::Anchor(_) => String::new(),
            PageBlock::List(data) => self.list(&data.items),
            PageBlock::BlockQuote(data) => self.quote(&data.blocks, data.credit.as_ref()),
            PageBlock::ExpandableBlockQuote(data) => self.quote(&data.blocks, data.credit.as_ref()),
            PageBlock::PullQuote(data) => {
                let text = self.tag("<i>", "</i>", self.rich_text(&data.text));
                self.with_credit(text, data.credit.as_ref())
            }
            PageBlock::Animation(data) => {
                self.media(&format!("🎞 {}", gettext("GIF")), data.caption.as_ref())
            }
            PageBlock::Audio(data) => {
                let name = [&data.audio.performer, &data.audio.title]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" — ");
                let name = if name.is_empty() {
                    gettext("Audio")
                } else {
                    name
                };
                self.media(&format!("🎵 {name}"), data.caption.as_ref())
            }
            PageBlock::Document(data) => self.media(
                &format!("📄 {}", data.document.file_name),
                data.caption.as_ref(),
            ),
            PageBlock::Photo(data) => {
                let label = format!("🖼 {}", gettext("Photo"));
                let label = self.link(&data.url, self.text(&label));
                self.media_markup(label, data.caption.as_ref())
            }
            PageBlock::Video(data) => {
                self.media(&format!("🎬 {}", gettext("Video")), data.caption.as_ref())
            }
            PageBlock::VoiceNote(data) => self.media(
                &format!("🎤 {}", gettext("Voice Message")),
                data.caption.as_ref(),
            ),
            PageBlock::Cover(data) => self.block(&data.cover),
            PageBlock::Embedded(data) => {
                let label = self.link(&data.url, self.text(&format!("🔗 {}", data.url)));
                self.media_markup(label, data.caption.as_ref())
            }
            PageBlock::EmbeddedPost(data) => {
                let author = self.tag("<b>", "</b>", self.text(&data.author));
                let content = self.blocks(&data.blocks, "\n");
                let quote = self.prefix_lines(
                    &[self.link(&data.url, author), content]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    QUOTE_PREFIX,
                );
                self.media_markup(quote, data.caption.as_ref())
            }
            PageBlock::Collage(data) => {
                self.media_markup(self.blocks(&data.blocks, "\n"), data.caption.as_ref())
            }
            PageBlock::Slideshow(data) => {
                self.media_markup(self.blocks(&data.blocks, "\n"), data.caption.as_ref())
            }
            PageBlock::ChatLink(data) => self.link(
                &format!("https://t.me/{}", data.username),
                self.text(&format!("💬 {}", data.title)),
            ),
            PageBlock::Table(data) => self.table(data),
            PageBlock::Details(data) => {
                let header = self.tag("<b>", "</b>", self.rich_text(&data.header));
                let content = self.prefix_lines(&self.blocks(&data.blocks, "\n"), INDENT);
                if content.is_empty() {
                    format!("▾ {header}")
                } else {
                    format!("▾ {header}\n{content}")
                }
            }
            PageBlock::RelatedArticles(data) => {
                let mut lines = vec![self.tag("<b>", "</b>", self.rich_text(&data.header))];
                lines.extend(data.articles.iter().map(|article| {
                    let title = if article.title.is_empty() {
                        &article.url
                    } else {
                        &article.title
                    };
                    format!("• {}", self.link(&article.url, self.text(title)))
                }));
                lines.retain(|line| !line.is_empty());
                lines.join("\n")
            }
            PageBlock::Map(data) => {
                let url = format!(
                    "https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map={zoom}/{lat}/{lon}",
                    lat = data.location.latitude,
                    lon = data.location.longitude,
                    zoom = data.zoom,
                );
                let label = self.link(&url, self.text(&format!("📍 {}", gettext("Location"))));
                self.media_markup(label, data.caption.as_ref())
            }
            PageBlock::ButtonRow(data) => data
                .buttons
                .iter()
                .map(|button| self.button(button))
                .collect::<Vec<_>>()
                .join(" "),
            PageBlock::Unsupported => {
                self.dim(self.tag("<i>", "</i>", self.text(&gettext("Unsupported block"))))
            }
        }
    }

    fn media(&self, label: &str, caption: Option<&types::PageBlockCaption>) -> String {
        self.media_markup(self.text(label), caption)
    }

    fn media_markup(&self, label: String, caption: Option<&types::PageBlockCaption>) -> String {
        let caption = caption
            .map(|caption| self.caption(caption))
            .unwrap_or_default();
        if caption.is_empty() {
            label
        } else {
            format!("{label}\n{caption}")
        }
    }

    fn caption(&self, caption: &types::PageBlockCaption) -> String {
        self.with_credit(self.rich_text(&caption.text), caption.credit.as_ref())
    }

    fn with_credit(&self, text: String, credit: Option<&RichText>) -> String {
        let credit = credit.map(|c| self.rich_text(c)).unwrap_or_default();
        if credit.is_empty() {
            text
        } else {
            let credit = self.dim(format!("— {credit}"));
            if text.is_empty() {
                credit
            } else {
                format!("{text}\n{credit}")
            }
        }
    }

    fn quote(&self, blocks: &[PageBlock], credit: Option<&RichText>) -> String {
        let text = self.with_credit(self.blocks(blocks, "\n"), credit);
        let text = self.tag("<i>", "</i>", text);
        self.prefix_lines(&text, QUOTE_PREFIX)
    }

    /// Puts `prefix` before each line. Markup tags may span lines; the
    /// prefix is plain text, so the markup stays valid.
    fn prefix_lines(&self, text: &str, prefix: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        text.split('\n')
            .map(|line| format!("{prefix}{line}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn list(&self, items: &[types::PageBlockListItem]) -> String {
        items
            .iter()
            .map(|item| {
                let mut marker = String::new();
                if item.has_checkbox {
                    marker.push_str(if item.is_checked { "☑ " } else { "☐ " });
                } else if !item.label.is_empty() {
                    marker.push_str(&self.text(&item.label));
                    marker.push(' ');
                } else if item.value != 0 {
                    marker.push_str(&format!("{}. ", item.value));
                } else {
                    marker.push_str("• ");
                }

                let content = self.blocks(&item.blocks, "\n");
                // Continuation lines line up under the first one.
                let continuation = " ".repeat(marker.chars().count());
                let mut lines = content.split('\n');
                let first = lines.next().unwrap_or_default();
                std::iter::once(format!("{marker}{first}"))
                    .chain(lines.map(|line| format!("{continuation}{line}")))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Renders a table in a monospace font, with its columns aligned.
    fn table(&self, table: &types::PageBlockTable) -> String {
        let plain = Renderer { markup: false };
        let rows: Vec<Vec<(String, String, bool)>> = table
            .cells
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| {
                        let (markup, text) = cell
                            .text
                            .as_ref()
                            .map(|t| (self.rich_text(t), plain.rich_text(t)))
                            .unwrap_or_default();
                        // A cell is on one line of the table.
                        let markup = markup.replace('\n', " ");
                        let text = text.replace('\n', " ");
                        (markup, text, cell.is_header)
                    })
                    .collect()
            })
            .collect();

        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let widths: Vec<usize> = (0..columns)
            .map(|column| {
                rows.iter()
                    .filter_map(|row| row.get(column))
                    .map(|(_, text, _)| text.chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect();

        let lines: Vec<String> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .enumerate()
                    .map(|(column, (markup, text, is_header))| {
                        let padding = " ".repeat(widths[column] - text.chars().count());
                        let cell = if *is_header {
                            self.tag("<b>", "</b>", markup.clone())
                        } else {
                            markup.clone()
                        };
                        format!("{cell}{padding}")
                    })
                    .collect::<Vec<_>>()
                    .join(" │ ")
                    .trim_end()
                    .to_owned()
            })
            .collect();

        let body = self.tag("<tt>", "</tt>", lines.join("\n"));
        let caption = table
            .caption
            .as_ref()
            .map(|c| self.rich_text(c))
            .unwrap_or_default();
        if caption.is_empty() {
            body
        } else {
            format!("{}\n{body}", self.tag("<b>", "</b>", caption))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> RichText {
        RichText::Plain(types::RichTextPlain {
            text: text.to_owned(),
        })
    }

    fn bold(text: RichText) -> RichText {
        RichText::Bold(Box::new(types::RichTextBold { text }))
    }

    fn paragraph(text: RichText) -> PageBlock {
        PageBlock::Paragraph(types::PageBlockParagraph { text })
    }

    fn message(blocks: Vec<PageBlock>, is_full: bool) -> types::RichMessage {
        types::RichMessage {
            blocks,
            is_rtl: false,
            is_full,
        }
    }

    fn item(value: i32, blocks: Vec<PageBlock>) -> types::PageBlockListItem {
        types::PageBlockListItem {
            label: String::new(),
            blocks,
            has_checkbox: false,
            is_checked: false,
            value,
            r#type: String::new(),
        }
    }

    #[test]
    fn paragraphs_are_formatted_and_escaped() {
        let message = message(
            vec![
                paragraph(RichText::RichTexts(types::RichTexts {
                    texts: vec![plain("a < "), bold(plain("137"))],
                })),
                paragraph(plain("second")),
            ],
            true,
        );
        assert_eq!(markup(&message), "a &lt; <b>137</b>\n\nsecond");
        assert_eq!(plain_text(&message), "a < 137\nsecond");
    }

    #[test]
    fn partial_messages_end_with_an_ellipsis() {
        let message = message(vec![paragraph(plain("137"))], false);
        assert_eq!(markup(&message), "137…");
        assert_eq!(plain_text(&message), "137");
    }

    #[test]
    fn links_are_escaped() {
        let text = RichText::Url(Box::new(types::RichTextUrl {
            text: plain("site"),
            url: "https://example.com/?a=1&b=137".to_owned(),
            is_cached: false,
        }));
        let message = message(vec![paragraph(text)], true);
        assert_eq!(
            markup(&message),
            "<a href=\"https://example.com/?a=1&amp;b=137\">site</a>"
        );
    }

    #[test]
    fn lists_are_numbered_and_nested() {
        let nested = PageBlock::List(types::PageBlockList {
            items: vec![item(0, vec![paragraph(plain("inner"))])],
        });
        let list = PageBlock::List(types::PageBlockList {
            items: vec![
                item(1, vec![paragraph(plain("one")), nested]),
                item(137, vec![paragraph(plain("two"))]),
            ],
        });
        assert_eq!(
            plain_text(&message(vec![list], true)),
            "1. one\n   • inner\n137. two"
        );
    }

    #[test]
    fn quotes_prefix_each_line() {
        let quote = PageBlock::BlockQuote(types::PageBlockBlockQuote {
            blocks: vec![paragraph(plain("a")), paragraph(plain("b"))],
            credit: Some(plain("c")),
        });
        assert_eq!(plain_text(&message(vec![quote], true)), "┃ a\n┃ b\n┃ — c");
    }

    #[test]
    fn table_columns_are_aligned() {
        let cell = |text: &str, is_header| types::PageBlockTableCell {
            text: Some(plain(text)),
            is_header,
            colspan: 1,
            rowspan: 1,
            align: tdlib::enums::PageBlockHorizontalAlignment::Left,
            valign: tdlib::enums::PageBlockVerticalAlignment::Top,
        };
        let table = PageBlock::Table(types::PageBlockTable {
            caption: None,
            cells: vec![
                vec![cell("n", true), cell("value", true)],
                vec![cell("137", false), cell("x", false)],
            ],
            is_bordered: false,
            is_striped: false,
            is_compact: false,
        });
        assert_eq!(
            plain_text(&message(vec![table.clone()], true)),
            "n   │ value\n137 │ x"
        );
        assert_eq!(
            markup(&message(vec![table], true)),
            "<tt><b>n</b>   │ <b>value</b>\n137 │ x</tt>"
        );
    }

    #[test]
    fn markup_is_valid_pango() {
        let message = message(
            vec![
                PageBlock::SectionHeading(types::PageBlockSectionHeading {
                    text: plain("Title & more"),
                    size: 1,
                }),
                PageBlock::Divider,
                PageBlock::Preformatted(types::PageBlockPreformatted {
                    text: plain("fn main() {\n    137\n}"),
                    language: "rust".to_owned(),
                }),
                PageBlock::BlockQuote(types::PageBlockBlockQuote {
                    blocks: vec![paragraph(bold(plain("q")))],
                    credit: None,
                }),
            ],
            true,
        );
        gtk::pango::parse_markup(&markup(&message), '\0').expect("valid markup");
    }
}
