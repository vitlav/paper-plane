# What tests what

Every feature and fix merged into `consolidated` from the forks, and the tests
that exercise it. `tests/check_coverage.py` checks this table against the
logs of a test run: every listed test must have run and passed, and every
merged commit (except translations, CI and docs) must be listed.

That shows the tests ran, not that they test the feature. `tests/mutations.py`
does: for every feature it breaks the merged code (a small, compiling partial
revert of the commit) and requires the listed test to fail; every row of the
table has at least one mutation (check_coverage.py checks that too). On
2026-11-22 all 92 mutations were caught, the end-to-end ones included.

Coverage is per behaviour, not per commit: an independent review on
2026-11-20 found behaviours of large commits that the first map missed. They
are covered now as far as listed below, and the rest is under "Known gaps".

glib catches panics inside futures spawned on a main context and only logs
them, so a GTK check does not fail on a panic in a spawned task. The
end-to-end tests do (they fail on "panicked" in the application log); GTK
checks call such code directly where they can.

Test kinds:

- `unit:<path>`: a Rust unit test (`cargo test` output, `test <path> ... ok`).
- `gtk:<line>`: a check inside the `ui::tests::gtk` test, which prints that line.
- `meson:<name>`: a Meson test (`<name> OK`).
- `e2e:<name>`: an end-to-end test of `tests/e2e/run.py` (`ok   <name>`).
- `fake:<name>`: a unit test of the fake TDLib (`tests/e2e/fake-tdjson`).
- `pack:<check>`: a check of `build-aux/check-packaging.py` (the Meson test
  `check-packaging`, not run by default: `meson test --setup packaging --suite packaging`): the doap file, the Flatpak manifest, the CI image, the
  dependency minimums, leftovers of removed code.
- `removed:<pattern>`: not in the merged code any more (`git grep` finds nothing).

| Commits | Feature or fix | Tests |
| --- | --- | --- |
| `91b84d0e` | Replies chat (#467) | `gtk:chat names and senders in the Replies chat`, `unit:ui::components::avatar::tests::appearance_of_special_chats`, `gtk:message rows: live locations, albums, Replies avatars, Copy Text`, `unit:model::chat::tests::replies_chat_on_both_data_centers`, `gtk:mute bar of the Replies chat`, `gtk:sender labels in the Replies chat`, `gtk:bubble senders in the Replies chat` |
| `afc9555f` `6c79d201` `9c1153d0` | Secret chat style (#625) | `gtk:secret chat style in the chat list`, `gtk:secret chat style in the chat history` |
| `d61f344a` | doap syntax (#572) | `pack:doap is well formed` |
| `d7cfd284` | Old GL renderer in the Flatpak (#631), not forced any more in next | `pack:flatpak lets GTK choose the renderer` |
| `6f2be144` | Dependency updates (#644) | `pack:meson requires the library versions the Rust bindings use`, `meson:clippy` |
| `1e1e3ad7` `eabdee5b` | tdlib-rs and TDLib 1.8.61 | `fake:tests::every_object_parses_as_tdlib_types`, `e2e:chat-list-open-and-send`, `e2e:replies-photos-and-files-are-sent` |
| `aef472b4` | Flatpak builder image in CI | `pack:CI builds with the image of the Flatpak runtime` |
| `c262fb70` `7d2956af` | Session inherits from Adw.Bin | `gtk:/app/drey/paper-plane/ui/session/mod.ui: Session` |
| `55153962` | GNOME 50 runtime | `pack:flatpak runtime is GNOME 50` |
| `7679e134` | Media download settings | `unit:model::media_manager::tests::per_kind_switches`, `unit:model::media_manager::tests::size_limits_are_inclusive`, `unit:model::media_manager::tests::master_switch_disables_everything`, `unit:model::media_manager::tests::settings_schema_has_the_auto_download_keys`, `unit:ui::session::content::message_row::file_status::tests::statuses_of_files`, `e2e:media-replies-reactions-and-permissions`, `e2e:photos-download-on-click-without-auto-download`, `e2e:quits-although-tdlib-hangs-at-exit` |
| `5418fc72` | Running in the background | `gtk:running in the background`, `e2e:runs-in-the-background`, `gtk:notifications are sent at once` |
| `b6522213` | Autoplay videos setting (removed again in `eaa45b1e`) | `removed:should_autoplay_videos`, `pack:the removed autoplay setting left nothing behind` |
| `78359245` | Message loading around the anchor | `unit:model::chat_history_model::tests::unread_chats_are_anchored_at_the_last_read_message`, `unit:model::chat_history_model::tests::new_messages_wait_while_not_at_the_newest`, `unit:model::chat_history_model::tests::new_messages_are_pushed_to_the_front`, `unit:model::chat_history_model::tests::loading_the_last_message_reaches_the_newest`, `unit:model::chat_history_model::tests::loads_fail_without_a_panic_once_the_chat_is_gone`, `e2e:chat-list-open-and-send`, `e2e:sending-reveals-the-message`, `e2e:media-replies-reactions-and-permissions`, `gtk:delayed view report after closing the chat`, `gtk:WebM stickers in the sticker widget`, `e2e:scrolling-loads-older-messages`, `e2e:jump-to-message-and-back-to-the-newest`, `e2e:scroll-down-reaches-the-newest-and-reads-the-chat`, `e2e:mention-button-goes-to-the-unread-mentions`, `unit:ui::session::content::chat_history::tests::scroll_down_always_ends_at_the_newest_message`, `unit:model::chat::tests::the_oldest_unread_mention_is_visited_first`, `e2e:reading-a-topic-resets-its-unread-count`, `unit:ui::session::content::chat_history::tests::messages_viewed_in_a_topic_are_read_in_the_topic`, `e2e:scroll-down-button-is-shown-above-the-bottom`, `e2e:scroll-down-button-follows-new-messages`, `e2e:scroll-down-button-after-switching-chats`, `unit:ui::session::content::chat_history::tests::only_the_bottom_of_the_newest_messages_is_sticky`, `e2e:scroll-down-button-is-hidden-in-a-short-chat`, `unit:ui::session::content::chat_history::tests::the_scroll_down_button_waits_for_the_history_to_be_filled`, `unit:tests::development_builds_have_their_own_accounts`, `unit:model::chat::tests::the_message_cache_holds_messages_weakly`, `unit:model::chat::tests::messages_dropped_from_the_tdlib_cache_are_not_deleted`, `unit:model::chat::tests::requests_after_the_session_is_gone_fail` |
| `eaa45b1e` | Media handling in chat (video rows, photo sizes, minithumbnails, albums) | `gtk:video messages`, `unit:utils::tests::photo_sizes_for_scale_factors`, `gtk:minithumbnail textures`, `unit:model::chat_history_model::tests::album_members_share_one_row`, `unit:ui::session::content::message_row::album_layout::tests::rows_fill_the_width_and_do_not_overlap`, `unit:model::media_album::tests::keeps_members_sorted_and_unique`, `gtk:message rows: live locations, albums, Replies avatars, Copy Text`, `gtk:chat list selection without chats`, `unit:ui::session::content::chat_history_row::tests::album_rows_view_all_members`, `gtk:animations play inline in their tile`, `e2e:gifs-play-and-pause-on-click` |
| `bf97c861` | Meson build fix (TDLib backend, history loading) | `pack:flatpak builds TDLib from source and links it`, `unit:model::chat_history_model::tests::new_messages_wait_while_not_at_the_newest` |
| `16f612cb` | Media viewer | `gtk:media viewer: open an album, close`, `unit:ui::session::content::media_viewer::tests::newer_entries_include_album_members`, `unit:ui::session::content::media_viewer::tests::viewer_items_of_messages`, `gtk:media viewer: paging to older media and navigation` |
| `3ddbaf12` | Playback manager | `gtk:playback manager` |
| `c1eecd89` | Video playback in the media viewer | `gtk:media viewer: open an album, close`, `gtk:media viewer page: video graphics offload`, `gtk:playback manager`, `gtk:media viewer page: video playback` |
| `f966e155` | Voice notes | `unit:ui::components::waveform::tests::decodes_base64_packed_samples`, `gtk:waveform widget`, `unit:ui::session::content::message_row::voice::tests::formats_minutes_and_seconds`, `gtk:voice notes play from their row` |
| `2bfb174c` | Video offloading | `gtk:media viewer page: video graphics offload` |
| `6a1fc081` | WebM stickers with libvpx | `unit:ui::components::webm_animation::tests::decodes_vp9_with_alpha`, `unit:ui::components::webm_animation::tests::decodes_vp8`, `unit:ui::components::webm_animation::tests::non_webm_file_is_reported`, `gtk:WebM stickers in the sticker widget` |
| `18fb29ce` | Message reactions | `unit:model::message_interaction_info::tests::reactions_of_new_messages_and_updates`, `unit:ui::session::content::message_row::reactions::imp::tests::chips_wrap_to_new_rows`, `gtk:reaction picker`, `e2e:media-replies-reactions-and-permissions` |
| `743880f7` | Select and copy text | `gtk:message label text selection`, `gtk:message label lookup for Copy Text`, `gtk:message rows: live locations, albums, Replies avatars, Copy Text`, `unit:utils::tests::emoji_are_shown_in_colour` |
| `ecdbe0b9` `3430fb73` `ffae468a` `dc8fb1cb` `71583b69` | In-tree tdlib-rs, API from the system TDLib schema | `fake:tests::every_object_parses_as_tdlib_types`, `e2e:chat-list-open-and-send` |
| `c7e6d966` `6a322b1f` `36d4c5ef` `4bbbf7ec` | Port to TDLib 1.8.65 | `e2e:chat-list-open-and-send`, `e2e:login-with-phone-number`, `gtk:drafts in the composer`, `unit:strings::tests::live_locations_are_named`, `e2e:search-finds-chats-contacts-and-public-chats`, `e2e:register-a-new-account`, `e2e:replies-photos-and-files-are-sent`, `gtk:sponsored message label` |
| `74f246d0` `345a4e1a` | Unsupported login states do not abort | `unit:model::client_state_auth::tests::unsupported_states_keep_the_current_page`, `e2e:survives-unsupported-auth-state` |
| `2a3fff37` | New clone! syntax | `pack:no clone! of the old syntax`, `meson:clippy` |
| `38bee205` `a32f9599` | Close the TDLib clients before quitting | `e2e:chat-list-open-and-send`, `e2e:login-with-phone-number` |
| `b62f8d7a` `e37f1b81` | Client view on logging out and closing | `gtk:client view while logging out and closing` |
| `73138846` `03905edf` | Test DC sessions apart | `unit:model::client_manager::tests::test_dc_sessions_are_kept_apart` |
| `9baeae5c` `7c7afe80` | Chat history without a patched GTK | `unit:model::reversed_list_model::tests::mirrors_changes_of_the_inner_model`, `e2e:chat-list-open-and-send` |
| `8261f0c9` `1217192b` | Flatpak uses the GTK of the runtime | `pack:flatpak uses the GTK of the runtime` |
| `3e9f575c` `1f2840ca` | Template test | `unit:ui::tests::gtk` |
| `18721f28` `788ffd24` | Login links as buttons | `meson:validate-ui` |
| `b9295d01` `e29b724f` | validate-ui reports link buttons | `meson:validate-ui` |
| `438e5f0c` | MediaDownloadButton registered | `gtk:/app/drey/paper-plane/ui/session/content/message_row/media_download_button.ui: PaplMediaDownloadButton` |
| `52b9fba2` | Merge resolution: secret chat property in next's history, Replies avatar, background vs. close | `gtk:secret chat style in the chat history`, `unit:ui::components::avatar::tests::appearance_of_special_chats`, `gtk:running in the background`, `e2e:chat-list-open-and-send` |

## New features

Zooming photos in the media viewer (buttons, Ctrl+plus/minus/0, pinching,
Ctrl+scrolling, double clicks and taps): `gtk:media viewer page: zooming a
photo`, `gtk:media viewer: zoom buttons and keys`, and the `zoom` mutations
in tests/mutations.py.

Swiping through the media viewer with a touchpad or a finger (the unzoomed
page lets the swipes through to the carousel) and hiding the navigation
buttons once the user swipes, until a mouse moves: `gtk:media viewer: zoom
buttons and keys`, `gtk:media viewer: paging to older media and navigation`,
and the `swipe` mutations in tests/mutations.py. The swipe itself needs a
touchpad or a touch screen and is not covered.

Creating groups and channels from the main menu (the members are chosen among
the contacts, a channel gets a description; the new chat is opened, and the
members whose privacy settings keep them out are named in a toast):
`e2e:new-group-and-channel`, `gtk:new group and channel dialog`,
`unit:ui::session::new_chat_dialog::tests::titles_of_new_chats`, and the
`new-chat` mutations in tests/mutations.py. Adding a photo to the new chat and
creating public chats (with a username) are not implemented yet.

Selectable text of the single selected message (a read-only GtkTextView that
replaces the label): `label::tests::links_to_spans` and the gtk checks `message
text view: swap, read-only and focus`, `links keep their targets`, `same height
as the label`, `selection is copied`, `selection mode: only the single selected
message gets a text view`, and the `selection text` mutations. Touch handles, the
magnifier and the long press that selects a word need a touch screen and are not
covered.

Forwarding with a chat picker: `model::chat::tests::forwarding_is_split_into_sorted_chunks`
and the gtk checks `chat picker: lists and filters the main chat list`, `chat
picker: activating a row emits chat-picked` and `selection mode: forward is
enabled only while selecting`, plus the `forward` mutations. The TDLib round
trip of `forwardMessages` is covered by the end-to-end test of the selection
mode.

Selecting messages (a long press on touch, the Select item of the message
menu, Ctrl+click, Esc or Cancel to leave, an album row selecting all its
members) and the selection bar with Reply (only for one message), Copy
("[HH:MM] Sender: text" per line, oldest first), Forward (through the chat
picker) and Delete (for everyone only if every message allows it): the unit
tests `message_selection::tests::toggle_adds_and_removes_groups` and
`formats_copied_lines`, the gtk checks `selection mode: header, action bar and
reply visibility`, `copy`, `album rows select all members`, `the Select item of
the message menu`, `mapped rows follow the selection and recycling`, `row check
mark follows recycling`, `deleted messages leave the selection`, `only the
single selected message gets a text view` and `forward is enabled only while
selecting`. The end-to-end tests `selection-copy-and-reply`, `selection-delete`
and `selection-forward` drive the selection through the automation bridge
against the fake TDLib: the header and bottom bar, the copied text, the single
message's text view, the `deleteMessages` request with its `revoke` flag, the
delete options from `getMessageProperties` (message 2 of the scenario can not be
deleted for everyone) and the `forwardMessages` request with its chats, ids and
`send_copy`. The `selection:` mutations in tests/mutations.py cover each of
these behaviours. The gesture wiring is driven by emitting the signals of the
row's gestures (`selection mode: taps, long press and the Select item of a row`):
a tap toggles in the mode and not outside it, claims the sequence so that links
and media do not activate, and a double click with a mouse claims without
toggling; a long press starts the mode; a selected message has no Select item;
links of a label are out of the way while selecting. The Escape shortcut and its
being disabled without a selection and behind the picker (`Escape leaves it`),
Reply needing a writable chat (`Reply needs a chat that can be written to`), the
Forward refusal for messages that can not be forwarded, the guard against a second
picker while the properties load and the picker closing (`Forward refuses, guards
and cancels`), the delete dialog's responses (`chat_history::tests`) and its
snapshot guard (`delete follows the choice for the same selection`) are covered
too, as is acting only on selected messages that are still known. Not covered: a
real touch (every tap toggling, claiming only on release, the scrolling that wins
over a tap; `message_row::tests::taps_toggle_every_time` covers the decision
only), Ctrl+click (no event state can be emitted), the AlertDialog and the
`GtkLabel` link claiming the touch outside selection mode (a long press or a drag
that starts on a link), the map of a location or venue opening on release, going
back on a phone leaving the mode, the picker not raising the on-screen keyboard
and the narrow layout of the action bar. Touch handles and scrolling need a touch
screen. The fake orders forwarded messages as a
pending `updateNewMessage` followed by `updateMessageSendSucceeded`, which is
inferred and not checked against TDLib.

Reactions of every type and the menu that a tap opens (as in Telegram for
phones). Chips under a message show emoji, custom emoji (their sticker,
fetched with `getCustomEmojiStickers` and cached) and the paid reaction (a
star that only shows the count; a tap on it goes to the message). The picker
of all reactions offers the top, recent and popular reactions with custom
emoji, never the paid one. A tap on a message (outside buttons, media and
anything else with its own click gesture, and not in the selection mode or as
the second tap of a double tap) opens the message menu, whose first row holds
the first six reactions and a button that opens the picker of all at the
same place. Covered by the unit tests
`model::message::reaction_tests::available_reactions_include_the_popular_ones_once`
and `reaction_keys_round_trip`, the gtk checks `reaction picker`, `reaction
pictures`, `quick reactions of the message menu`, `message menu: taps on
clickable parts are theirs` and `message menu: a tap opens it, except on
buttons and while selecting`, and the end-to-end test
`media-replies-reactions-and-permissions` (custom emoji and paid chips, a custom
emoji sent as one, a paid one never sent, the menu with its reactions rendered to
`message-menu.png`), plus the `reactions:` and `tap menu:` mutations. Not
covered: a real touch (the tap gesture is touch-only and driven by its signal),
the scrolling drag cancelling the tap, the sticker of a custom emoji from a real
TDLib (the fake has none, so the picture stays empty) and the narrow layout of
the menu on a phone.

Rich messages (`messageRichMessage`: the blocks rendered as Pango markup in the
text bubble, plain text in the chat list, replies and notifications):
`unit:rich_message::tests::paragraphs_are_formatted_and_escaped`,
`unit:rich_message::tests::partial_messages_end_with_an_ellipsis`,
`unit:rich_message::tests::links_are_escaped`,
`unit:rich_message::tests::lists_are_numbered_and_nested`,
`unit:rich_message::tests::quotes_prefix_each_line`,
`unit:rich_message::tests::table_columns_are_aligned`,
`unit:rich_message::tests::markup_is_valid_pango`,
`unit:strings::tests::rich_messages_are_shown_as_plain_text`, and the
`rich message:` mutations. Not covered: fetching the full message of a partial
one (`getFullRichMessage`, the fake TDLib has no rich messages) and the bubble
in a running application.

The composer (fix/composer-input): an opened chat or forum topic puts the
cursor into it; a long text grows it a line at a time, the text filling it
from the top edge to the bottom one (GTK kept the scroll of a text view
resized during its scroll animation, so the text hid under the top edge above
an empty strip), and once it is at its highest the text is scrolled to the
cursor; a long press on a touchscreen opens the menu of the text (paste,
emoji...): `e2e:composer-grows-with-the-text`,
`e2e:composer-menu-on-long-press`,
`unit:ui::components::message_entry::tests::the_scroll_range_is_stale_unless_it_is_the_height`,
and the `fix/composer-input` mutations in tests/mutations.py. The long press
itself needs a touchscreen; the tests open the menu as its handler does.

## Known gaps

None. The behaviour that the independent review of 2026-11-20 found untested is
tested since 2026-11-22 (the rows above), and every such test has a mutation.
Writing the tests found and fixed four bugs: the media viewer showed the
previous button at its oldest item, the first click on an animation did not
play it, the mute and loop settings of a stream closed by a previous
playback were lost (animations in the viewer stopped looping), and model
requests started after quitting panicked.

Notes:

- The hang that `libc::_exit` after the application run avoids (7679e134)
  is reproduced by the fake TDLib (`hang_at_exit`: an `atexit` handler that
  never returns, as the static destructors of libtdjson can):
  `quits-although-tdlib-hangs-at-exit` quits with exit code 0, and with
  `std::process::exit` instead it hangs (the mutation is caught).
- The model constructors and update handlers call `session_()`
  synchronously, without an `await` in between, while the session handles
  its updates, so they cannot outlive it; the tests that build messages,
  forwards and replies run them. The asynchronous requests, which can, are
  checked (`requests_after_the_session_is_gone_fail`).
- GTK prints a GStreamer critical (`g_object_unref` on a NULL player) when a
  `GtkMediaFile` is closed while it is still preparing; this is in GTK, the
  tests wait until the stream plays before stopping it.
