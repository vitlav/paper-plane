use std::cell::Cell;
use std::cell::RefCell;

use glib::clone;
use glib::Properties;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::FileStatus;
use crate::model;
use crate::model::MediaType;
use crate::ui::session::player_stream::PlayerStream;
use crate::ui::MediaViewer;
use crate::ui::ViewerEntry;
use crate::ui::ViewerItem;

const ANIMATION_INDICATOR_LABEL: &str = "GIF";

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::MediaVideoTile)]
    pub(crate) struct MediaVideoTile {
        /// The aspect ratio (width over height) of the media shown by this
        /// tile, used by the album grid to compute the tile size.
        #[property(get, default = 1.0)]
        pub(super) aspect_ratio: Cell<f64>,
        pub(super) overlay: gtk::Overlay,
        pub(super) picture: super::super::MediaPicture,
        pub(super) indicator: gtk::Label,
        pub(super) download_button: super::super::MediaDownloadButton,
        pub(super) click: gtk::GestureClick,
        pub(super) loader: super::super::MediaLoader,
        /// Whether the current media is an animation (GIF).
        pub(super) is_animation: Cell<bool>,
        /// The duration of the video in seconds. Always zero for animations.
        pub(super) video_duration_secs: Cell<i64>,
        /// The most recent state of the media file of this tile, as
        /// reported by the loader.
        pub(super) file: RefCell<Option<tdlib::types::File>>,
        /// The items of the media album this tile belongs to, together with
        /// the index of this tile's item, used to open the media viewer on
        /// the whole album.
        ///
        /// This is only set for the tiles of a media album; the tiles of
        /// single media messages open the viewer on their own media only.
        pub(super) viewer_context: RefCell<Option<(Vec<ViewerEntry>, usize)>>,
        /// The message this tile displays.
        ///
        /// The media viewer needs it for browsing the media of the chat of
        /// the message.
        pub(super) message: glib::WeakRef<model::Message>,
        /// The loaded media stream, if any. Only animations own a stream in
        /// the chat; videos are played in the media viewer.
        pub(super) media: RefCell<Option<PlayerStream>>,
        pub(super) prepared_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        /// Whether the playback should start as soon as the media stream is
        /// ready, as a result of an explicit user action. Only animations
        /// use this: videos are opened in the media viewer.
        pub(super) pending_play: Cell<bool>,
        /// Whether the video file has been loaded into a media stream.
        /// This is set to true in [`Self::prepare_video`] and reset when
        /// the stream is closed, so that the stream is only created once
        /// per media lifetime.
        pub(super) media_prepared: Cell<bool>,
        /// The shared preview component rendering the minithumbnail or the
        /// high-resolution thumbnail.
        pub(super) thumbnail: super::super::MediaThumbnail,
        /// Whether the playback was paused with an explicit user action.
        ///
        /// A playback paused this way is never resumed automatically,
        /// in contrast to a playback paused because the content went out
        /// of sight.
        pub(super) user_paused: Cell<bool>,
        /// Whether enough of the preview intersects with the visible area
        /// of the chat history.
        pub(super) visible_on_screen: Cell<bool>,
        /// The scroll adjustments of the enclosing scrolled window together
        /// with their connected signal handler ids, used for tracking the
        /// visibility on screen. It is only set while this widget is mapped.
        /// The vertical adjustment comes first.
        pub(super) adjustment_handlers: RefCell<Vec<(gtk::Adjustment, glib::SignalHandlerId)>>,
        /// The list view showing this widget, used as a coordinate space
        /// for computing the visibility on screen.
        pub(super) list_view: glib::WeakRef<gtk::ListView>,
        pub(super) click_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) loader_handler_id: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaVideoTile {
        const NAME: &'static str = "PaplMediaVideoTile";
        type Type = super::MediaVideoTile;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for MediaVideoTile {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.set_layout_manager(Some(gtk::BinLayout::new()));

            self.aspect_ratio.set(1.0);

            self.picture.set_hexpand(true);
            self.picture.set_vexpand(true);
            self.overlay.set_child(Some(&self.picture));

            self.thumbnail.set_hexpand(true);
            self.thumbnail.set_vexpand(true);
            self.overlay.add_overlay(&self.thumbnail);

            self.indicator.set_halign(gtk::Align::Start);
            self.indicator.set_valign(gtk::Align::Start);
            self.indicator.add_css_class("osd-indicator");
            self.overlay.add_overlay(&self.indicator);

            self.download_button.set_halign(gtk::Align::Center);
            self.download_button.set_valign(gtk::Align::Center);
            self.overlay.add_overlay(&self.download_button);

            self.click.set_button(1);
            self.overlay.add_controller(self.click.clone());

            self.overlay.set_parent(&*obj);

            let handler_id = self.loader.connect_status_notify(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.update_status();
                }
            ));
            *self.loader_handler_id.borrow_mut() = Some(handler_id);
        }

        fn dispose(&self) {
            if let Some(handler_id) = self.loader_handler_id.borrow_mut().take() {
                self.loader.disconnect(handler_id);
            }

            self.thumbnail.unparent();
            self.overlay.unparent();
        }
    }

    impl WidgetImpl for MediaVideoTile {
        fn map(&self) {
            self.parent_map();

            // The download is started when the widget is shown, so that
            // videos that are only scrolled past are not downloaded.
            let obj = self.obj();
            let imp = obj.imp();
            imp.loader.maybe_start_auto_download();

            if let Some(session) = imp.loader.session() {
                imp.thumbnail.maybe_download_thumbnail(&session);
            }
            obj.try_show_thumbnail();

            obj.attach_visibility_tracker();
        }

        fn unmap(&self) {
            // The media pipeline is stopped as soon as the widget goes out
            // of sight, so that a merely paused pipeline does not keep its
            // resources allocated.
            let obj = self.obj();
            let imp = obj.imp();

            // Only animations own a media stream in the chat.
            if imp.is_animation.get() {
                obj.close_media();
            }

            obj.detach_visibility_tracker();
            self.parent_unmap();
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);

            if self.obj().is_mapped() {
                self.obj().update_visible_on_screen();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MediaVideoTile(ObjectSubclass<imp::MediaVideoTile>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MediaVideoTile {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// A tile of a media album (or a single media message) showing a video or an
/// animation (GIF).
impl MediaVideoTile {
    /// Shows the given video.
    pub(crate) fn set_video(
        &self,
        session: &model::ClientStateSession,
        video: &tdlib::types::Video,
    ) {
        self.update_media(
            session,
            &video.video,
            video.width as f64 / video.height as f64,
            video.duration as i64,
            false,
            video.minithumbnail.as_ref(),
            video.thumbnail.as_ref(),
        );
    }

    /// Shows the given animation (GIF).
    pub(crate) fn set_animation(
        &self,
        session: &model::ClientStateSession,
        animation: &tdlib::types::Animation,
    ) {
        self.update_media(
            session,
            &animation.animation,
            animation.width as f64 / animation.height as f64,
            0,
            true,
            animation.minithumbnail.as_ref(),
            animation.thumbnail.as_ref(),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn update_media(
        &self,
        session: &model::ClientStateSession,
        file: &tdlib::types::File,
        aspect_ratio: f64,
        duration_secs: i64,
        is_animation: bool,
        minithumbnail: Option<&tdlib::types::Minithumbnail>,
        thumbnail: Option<&tdlib::types::Thumbnail>,
    ) {
        let imp = self.imp();

        // This widget may be reused for other media, in which case the
        // playback of the previous media needs to be stopped.
        self.reset_media_state();

        imp.is_animation.set(is_animation);
        imp.video_duration_secs.set(duration_secs);
        *imp.file.borrow_mut() = Some(file.clone());
        // The loader still refers to the previous media here, so the
        // indicator is finalized by `update_status` after binding below.
        self.update_indicator();

        imp.picture.set_paintable(gdk::Paintable::NONE);

        imp.aspect_ratio.set(aspect_ratio);
        self.notify("aspect-ratio");
        imp.picture.set_aspect_ratio(aspect_ratio);

        imp.loader.bind(session, MediaType::Video, file);
        self.update_status();

        // Store the low-resolution preview and the high-resolution thumbnail,
        // so that the preview is never empty. The component's generation is
        // bumped before binding the media, so that in-flight asynchronous
        // operations for the previous media are discarded.
        imp.thumbnail.set_preview(minithumbnail);
        imp.thumbnail.set_thumbnail(thumbnail);
        imp.thumbnail.bump_generation();

        // If the widget is already shown, the pending downloads must be
        // started right away instead of waiting for the next mapping.
        if self.is_mapped() {
            imp.loader.maybe_start_auto_download();
            imp.thumbnail.maybe_download_thumbnail(session);
        }
    }

    /// Updates the widgets according to the status of the loader.
    fn update_status(&self) {
        let imp = self.imp();
        let status = imp.loader.status();

        match status {
            FileStatus::Downloaded => {
                imp.download_button.set_visible(false);

                // Show the preview until the media is playing, so that the
                // tile is not empty.
                self.try_show_thumbnail();

                if imp.is_animation.get() {
                    // Animations are played manually by clicking.
                    self.connect_playback_toggle_handler();
                } else {
                    // Videos are opened in the media viewer on click.
                    self.connect_open_viewer_handler();
                }
            }
            FileStatus::Downloading(progress) => {
                let manual = !imp.loader.is_auto();

                imp.download_button.set_visible(manual);
                imp.download_button
                    .set_status(FileStatus::Downloading(progress));

                if manual {
                    // Clicking again cancels the download.
                    self.replace_click_handler(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move |_, _, _, _| {
                            obj.imp().loader.cancel_download();
                        }
                    ));
                } else {
                    self.disconnect_click_handler();
                }
            }
            FileStatus::CanBeDownloaded => {
                imp.download_button.set_visible(true);
                imp.download_button.set_status(FileStatus::CanBeDownloaded);

                self.replace_click_handler(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _, _, _| {
                        obj.imp().loader.request_download();
                    }
                ));
            }
            // Videos are never uploaded by this client.
            FileStatus::Uploading(_) => {}
        }

        // The indicator depends on the loader status: it shows the file
        // size while the download is pending.
        self.update_indicator();
    }

    /// Loads the video or animation located at `path` into a media stream
    /// without starting the playback.
    ///
    /// The playback is started as soon as the stream is ready, if a playback
    /// was requested meanwhile. Clicking the preview toggles the playback.
    ///
    /// Only animations reach this: videos are opened in the media viewer
    /// instead.
    fn prepare_video(&self, path: &glib::GString) {
        let imp = self.imp();

        self.reset_media_state();

        // The media may have been downloaded right before this call.
        imp.download_button.set_visible(false);

        // The pipeline of the stream changes its state on a worker thread,
        // so that loading and closing it never blocks the main thread.
        let media = PlayerStream::new();
        media.set_muted(true);
        media.set_loop(imp.is_animation.get());
        media.load(path.as_str());

        // Start the playback as soon as the stream is ready, if a playback
        // was requested meanwhile.
        let handler_id = media.connect_prepared_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                let imp = obj.imp();
                imp.prepared_handler_id.take();
                // The preview is an overlay above the picture: once the
                // stream has its first frame, it must step aside, or it
                // hides the animation playing below it.
                imp.thumbnail.set_visible(false);
                obj.maybe_start_playback();
            }
        ));
        *imp.prepared_handler_id.borrow_mut() = Some(handler_id);

        *imp.media.borrow_mut() = Some(media.clone());
        imp.picture.set_paintable(Some(&media));

        imp.media_prepared.set(true);
    }

    /// Stops the playback and drops the current media, resetting all
    /// associated state.
    ///
    /// This is used when the media is replaced or when this widget is
    /// recycled for other media. The media metadata (animation type and
    /// duration) is kept, as the callers set it anew right after this.
    fn reset_media_state(&self) {
        self.close_media();

        self.imp().user_paused.set(false);
    }

    /// Stops the playback and closes the current media stream, freeing the
    /// resources of the underlying pipeline.
    ///
    /// Closing the stream is essential: merely pausing it would keep a full
    /// media pipeline, with its decoders and buffers, allocated for media
    /// that is out of sight. The pipeline is torn down on the worker thread
    /// of the stream, so a stuck pipeline cannot freeze the UI. The loader
    /// binding and the media metadata are kept, so that the stream can be
    /// prepared again later with [`Self::maybe_prepare_media`].
    fn close_media(&self) {
        let imp = self.imp();

        if let Some(handler_id) = imp.prepared_handler_id.take() {
            if let Some(media) = imp.media.borrow().as_ref() {
                media.disconnect(handler_id);
            }
        }

        if let Some(media) = imp.media.borrow_mut().take() {
            // Unloading stops the pipeline on the worker thread of the
            // stream, which shuts down once the stream is dropped.
            media.unload();
        }

        imp.pending_play.set(false);
        imp.media_prepared.set(false);

        // The click handler is kept: it is set by `update_status` according
        // to the file status, which closing the stream does not change.
        // Dropping it here made the tile ignore clicks after the first one,
        // and after it was scrolled out of sight and back.

        // Show the preview, so that the tile is not empty once the
        // media stream is closed.
        imp.thumbnail.set_visible(true);
        self.try_show_thumbnail();
    }

    /// Prepares the media stream from the bound file if it has been downloaded
    /// and the stream has not been prepared yet.
    ///
    /// This is only called when the user explicitly clicks to play, so that
    /// videos that are merely shown on screen do not keep a pipeline alive.
    fn maybe_prepare_media(&self) {
        let imp = self.imp();

        if imp.media_prepared.get() || imp.media.borrow().is_some() {
            return;
        }

        if imp.loader.status() == FileStatus::Downloaded {
            if let Some(path) = imp.loader.path() {
                self.prepare_video(&path);
            }
        }

        // The thumbnail may have been downloaded already.
        self.try_show_thumbnail();
    }

    /// Shows the thumbnail as a preview if it has been downloaded already.
    ///
    /// The video stream is not replaced while it is playing, so that the
    /// playback is not interrupted.
    fn try_show_thumbnail(&self) {
        let imp = self.imp();

        if imp.media.borrow().is_some() {
            // The video stream is playing, so the thumbnail is not needed.
            return;
        }

        imp.thumbnail.try_show_thumbnail();
    }

    /// Starts the playback if it has been explicitly requested and the
    /// current state allows it: the media must be prepared and visible on
    /// screen, not paused by the user.
    fn maybe_start_playback(&self) {
        let imp = self.imp();

        if !imp.pending_play.get() {
            return;
        }

        if !imp.visible_on_screen.get() || imp.user_paused.get() {
            return;
        }

        let media = match imp.media.borrow().as_ref() {
            Some(media) => media.clone(),
            None => return,
        };

        if !media.is_prepared() || media.is_playing() {
            return;
        }

        media.play();
        imp.pending_play.set(false);
    }

    /// Pauses the playback because the content went out of sight.
    ///
    /// The playback is only resumed when the user clicks to play again.
    fn pause_for_invisibility(&self) {
        if let Some(media) = &*self.imp().media.borrow() {
            if media.is_playing() {
                media.pause();
            }
        }
    }

    /// Clicking the media preview starts or pauses the playback.
    ///
    /// If the video has not been loaded into a media stream yet, the stream
    /// is created on demand and playback starts as soon as it is ready.
    fn toggle_playback(&self) {
        let imp = self.imp();

        // The visibility is only recomputed on scrolling and on allocation
        // while mapped; a tile allocated before it was mapped in a chat
        // that is not scrolled afterwards would still count as hidden.
        if self.is_mapped() {
            self.update_visible_on_screen();
        }

        if imp.media.borrow().is_none() {
            // The video has not been decoded yet. Create the stream and
            // start playback as soon as it is ready. Requested after the
            // stream is created, which resets the pending playback.
            self.maybe_prepare_media();
            imp.pending_play.set(true);
            self.maybe_start_playback();
            return;
        }

        let media = match imp.media.borrow().as_ref() {
            Some(media) => media.clone(),
            None => return,
        };

        if media.is_playing() {
            imp.user_paused.set(true);
            imp.pending_play.set(false);
            media.pause();
        } else {
            imp.user_paused.set(false);
            imp.pending_play.set(false);
            // If the stream is not ready yet, the playback starts as soon
            // as it is.
            if media.is_prepared() {
                media.play();
            } else {
                imp.pending_play.set(true);
            }
        }
    }

    /// Updates the label of the OSD indicator according to the current media
    /// and the status of the loader.
    ///
    /// Animations show a static label. Videos show their duration, plus the
    /// file size as long as the file has to be downloaded manually.
    fn update_indicator(&self) {
        let imp = self.imp();

        if imp.is_animation.get() {
            imp.indicator.set_label(ANIMATION_INDICATOR_LABEL);
            return;
        }

        let mut label = format_duration(imp.video_duration_secs.get());

        if imp.loader.status() == FileStatus::CanBeDownloaded {
            label.push(' ');
            label.push_str(&glib::format_size(imp.loader.size()));
        }

        imp.indicator.set_label(&label);
    }

    /// Starts tracking whether this widget is visible on screen.
    ///
    /// This watches the adjustments of the enclosing scrolled window and
    /// computes the intersection between this widget and the visible area
    /// of the chat history on every change.
    fn attach_visibility_tracker(&self) {
        let imp = self.imp();

        if !imp.adjustment_handlers.borrow().is_empty() {
            return;
        }

        let scrolled_window = self
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>();
        let list_view = self
            .ancestor(gtk::ListView::static_type())
            .and_downcast::<gtk::ListView>();

        let (Some(scrolled_window), Some(list_view)) = (scrolled_window, list_view) else {
            log::warn!("Couldn't track the visibility of a video: no chat history found");
            return;
        };

        imp.list_view.set(Some(&list_view));

        let handler_pairs = [scrolled_window.vadjustment(), scrolled_window.hadjustment()]
            .into_iter()
            .map(|adjustment| {
                let handler_id = adjustment.connect_value_changed(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| {
                        obj.update_visible_on_screen();
                    }
                ));
                (adjustment, handler_id)
            })
            .collect();
        *imp.adjustment_handlers.borrow_mut() = handler_pairs;

        self.update_visible_on_screen();
    }

    /// Stops tracking the visibility on screen and pauses the playback.
    fn detach_visibility_tracker(&self) {
        let imp = self.imp();

        for (adjustment, handler_id) in imp.adjustment_handlers.borrow_mut().drain(..) {
            adjustment.disconnect(handler_id);
        }

        imp.list_view.set(None);

        self.set_visible_on_screen(false);
    }

    /// Computes whether this widget is sufficiently visible on screen.
    ///
    /// The content counts as visible when at least one third of its preview
    /// intersects with the visible area of the chat history. Requiring more
    /// than a single pixel avoids starting the playback during fast
    /// scrolling.
    fn update_visible_on_screen(&self) {
        let imp = self.imp();

        let computed = (|| {
            let list_view = imp.list_view.upgrade()?;

            let width = imp.picture.width() as f32;
            let height = imp.picture.height() as f32;
            if width <= 0.0 || height <= 0.0 {
                return None;
            }

            let bounds = imp.picture.compute_bounds(&list_view)?;

            // The area of the chat history that is currently visible. The
            // list view scrolls itself: it places its rows already shifted
            // by the scroll offset, so the bounds are relative to its
            // visible area, not to the whole scrollable content.
            let viewport_rect = gtk::graphene::Rect::new(
                0.0,
                0.0,
                list_view.width() as f32,
                list_view.height() as f32,
            );

            let intersection = bounds.intersection(&viewport_rect)?;

            Some(intersection.area() * 3.0 >= bounds.area())
        })();

        let visible_on_screen = computed.unwrap_or(false);

        self.set_visible_on_screen(visible_on_screen);
    }

    /// Sets whether this widget is sufficiently visible on screen and
    /// pauses the playback when it goes out of sight. A playback that was
    /// requested by the user while the content was off screen is resumed
    /// once the content becomes visible again.
    fn set_visible_on_screen(&self, visible_on_screen: bool) {
        let imp = self.imp();

        if imp.visible_on_screen.get() == visible_on_screen {
            return;
        }
        imp.visible_on_screen.set(visible_on_screen);

        if visible_on_screen {
            if imp.pending_play.get() {
                self.maybe_start_playback();
            }
        } else {
            self.pause_for_invisibility();
        }
    }

    /// Replaces the click gesture handler of the media preview.
    fn replace_click_handler<F: Fn(&gtk::GestureClick, i32, f64, f64) + 'static>(&self, f: F) {
        let click = self.imp().click.clone();

        let handler_id = click.connect_released(f);

        if let Some(handler_id) = self.imp().click_handler_id.borrow_mut().replace(handler_id) {
            click.disconnect(handler_id);
        }
    }

    fn disconnect_click_handler(&self) {
        if let Some(handler_id) = self.imp().click_handler_id.borrow_mut().take() {
            self.imp().click.disconnect(handler_id);
        }
    }

    /// Connects the click gesture to start or pause the playback.
    fn connect_playback_toggle_handler(&self) {
        self.replace_click_handler(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _, _| {
                obj.toggle_playback();
            }
        ));
    }

    /// Connects the click gesture to open the media viewer.
    fn connect_open_viewer_handler(&self) {
        self.replace_click_handler(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _, _| {
                obj.open_viewer();
            }
        ));
    }

    /// Whether this tile shows an animation (GIF).
    pub(crate) fn is_animation(&self) -> bool {
        self.imp().is_animation.get()
    }

    /// The state of the inline playback: `none` without a media stream,
    /// `loading` until the stream is ready, then `playing` or `paused`.
    pub(crate) fn playback_state(&self) -> &'static str {
        match &*self.imp().media.borrow() {
            None => "none",
            Some(media) if !media.is_prepared() => "loading",
            Some(media) if media.is_playing() => "playing",
            Some(_) => "paused",
        }
    }

    /// Whether the preview (minithumbnail or thumbnail) is drawn above the
    /// picture of the stream, hiding it.
    pub(crate) fn is_preview_shown(&self) -> bool {
        let thumbnail = &self.imp().thumbnail;
        thumbnail.is_visible() && thumbnail.has_paintable()
    }

    /// The width of the preview in pixels, see
    /// [`MediaThumbnail::preview_width`].
    pub(crate) fn preview_width(&self) -> i32 {
        self.imp().thumbnail.preview_width()
    }

    /// Whether enough of the tile is visible on screen for its playback.
    pub(crate) fn is_visible_on_screen(&self) -> bool {
        self.imp().visible_on_screen.get()
    }

    /// Clicks the preview, through the click gesture as a click of the
    /// pointer does, so that whatever handler the tile has connected runs.
    pub(crate) fn click(&self) {
        self.imp()
            .click
            .emit_by_name::<()>("released", &[&1i32, &0.0f64, &0.0f64]);
    }

    /// Sets the message this tile displays.
    pub(crate) fn set_message(&self, message: &model::Message) {
        self.imp().message.set(Some(message));
    }

    /// Sets the entries of the media album this tile belongs to, together
    /// with the index of this tile's entry.
    ///
    /// Clicking the tile opens the media viewer on the whole album, at the
    /// entry of this tile.
    pub(crate) fn set_viewer_context(&self, entries: Vec<ViewerEntry>, index: usize) {
        *self.imp().viewer_context.borrow_mut() = Some((entries, index));
    }

    /// Builds the viewer item of the media of this tile.
    ///
    /// The file is taken from the loader, which tracks the file updates, so
    /// that it is more recent than the snapshot of the message content.
    pub(crate) fn viewer_item(&self) -> Option<ViewerItem> {
        let imp = self.imp();

        Some(ViewerItem::Video {
            file: imp.loader.file()?,
            placeholder: imp.thumbnail.preview_texture(),
            is_animation: imp.is_animation.get(),
        })
    }

    /// Opens the media viewer with the media of this tile.
    ///
    /// The tile of a media album opens the viewer on the whole album, at
    /// its own entry. The low-resolution preview is passed along, so that
    /// the viewer has something to show while the media is decoded.
    fn open_viewer(&self) {
        let imp = self.imp();

        let Some(message) = imp.message.upgrade() else {
            return;
        };

        let chat = message.chat_();

        if let Some((entries, index)) = &*imp.viewer_context.borrow() {
            MediaViewer::present(self, &chat, entries.clone(), *index);
            return;
        }

        let Some(item) = self.viewer_item() else {
            return;
        };

        MediaViewer::present(
            self,
            &chat,
            vec![ViewerEntry {
                item,
                message_id: message.id(),
            }],
            0,
        );
    }
}

/// Formats a duration in seconds as `h:mm:ss`, or as `m:ss` if it is shorter
/// than an hour.
fn format_duration(time: i64) -> String {
    let seconds = time % 60;
    let minutes = (time % (60 * 60)) / 60;
    let hours = time / (60 * 60);

    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Checks of the inline playback of animations (eaa45b1e) that need GTK,
/// see `ui::tests`.
#[cfg(test)]
pub(crate) fn gtk_check() {
    use crate::model::test_support::*;
    use crate::ui::session::playback_manager;

    eprintln!("animations play inline in their tile");

    isolated(|| {
        let session = session();
        let path = playback_manager::tests::silent_wav("animation");
        let mut animation_file = file(700);
        animation_file.local.path = path.to_str().unwrap().to_owned();
        animation_file.local.is_downloading_completed = true;
        animation_file.local.downloaded_size = animation_file.size;
        let animation = tdlib::types::Animation {
            duration: 1,
            width: 320,
            height: 240,
            file_name: "loop.mp4".to_owned(),
            mime_type: "video/mp4".to_owned(),
            has_stickers: false,
            minithumbnail: Some(tdlib::types::Minithumbnail {
                width: 1,
                height: 1,
                data: glib::base64_encode(
                    &gdk::MemoryTexture::new(
                        1,
                        1,
                        gdk::MemoryFormat::R8g8b8a8,
                        &glib::Bytes::from_owned(vec![255u8, 0, 0, 255]),
                        4,
                    )
                    .save_to_png_bytes(),
                )
                .into(),
            }),
            thumbnail: None,
            animation: animation_file,
        };

        let tile = MediaVideoTile::default();
        tile.set_animation(&session, &animation);
        let imp = tile.imp();
        imp.visible_on_screen.set(true);
        assert!(imp.media.borrow().is_none(), "decoded before it was played");

        let context = glib::MainContext::ref_thread_default();
        let wait = |playing: bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let media = imp.media.borrow().clone();
                if media.as_ref().is_some_and(|m| m.is_playing() == playing)
                    || std::time::Instant::now() > deadline
                {
                    return media;
                }
                context.iteration(false);
            }
        };

        // A click creates the stream and plays it, muted and looping, as
        // soon as it is ready.
        tile.toggle_playback();
        assert!(tile.is_preview_shown(), "no preview before the playback");
        let media = wait(true).expect("a media stream");
        assert!(
            media.is_playing(),
            "the animation did not start: {:?}",
            media.error()
        );
        assert!(media.is_muted());
        assert!(media.is_loop());
        // The preview is an overlay above the stream, which it would hide.
        assert!(
            !tile.is_preview_shown(),
            "the preview hides the playing animation"
        );

        // Another click pauses it, and it stays paused.
        tile.toggle_playback();
        assert!(!media.is_playing());
        assert!(imp.user_paused.get());
        tile.maybe_start_playback();
        assert!(!media.is_playing());

        // Played again, it pauses when scrolled out of sight.
        tile.toggle_playback();
        wait(true);
        assert!(media.is_playing());
        tile.pause_for_invisibility();
        assert!(!media.is_playing());

        // The tile keeps reacting to clicks once its stream is closed, as
        // when it is scrolled out of sight and back.
        assert!(imp.click_handler_id.borrow().is_some());
        tile.close_media();
        assert!(
            imp.click_handler_id.borrow().is_some(),
            "the tile ignores clicks once its stream is closed"
        );
        assert!(
            tile.is_preview_shown(),
            "the tile is empty once its stream is closed"
        );
    });
}
