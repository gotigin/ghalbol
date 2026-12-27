//! The page that takes a photo for a chat. The photo goes on to the page before sending.

use ghalbol_core::host::MissingPermissions;
use ghalbol_core::photo_camera;
use makepad_widgets::*;

use crate::app_call::AfterQuestion;
use crate::chat_helpers::*;
use crate::{App, i18n};

/// Pictures between two looks at how the screen is turned.
const LOOK_AT_SCREEN_EVERY: u32 = 15;

/// The open page.
pub(crate) struct CameraPage {
    front: bool,
    /// The button was pressed; the photo is not there yet.
    taking: bool,
    pictures: u32,
}

impl App {
    /// Take a photo for the open chat, after Android's question if it was not allowed yet.
    pub(crate) fn ask_for_camera_page(&mut self, cx: &mut Cx) {
        if self.open_peer.is_empty() || self.only_chat {
            return;
        }
        if self.call_open && self.call.view.video {
            self.show_chat_error(cx, i18n::tr("msg_camera_in_call"));
        } else if !self.ask_first(false, true, AfterQuestion::Photo) {
            self.open_camera_page(cx);
        }
    }

    pub(crate) fn open_camera_page(&mut self, cx: &mut Cx) {
        if self.open_peer.is_empty() || self.page_hides_chat() || self.camera_page.is_some() {
            return;
        }
        if MissingPermissions::now().has(MissingPermissions::CAMERA) {
            self.open_allow_page(cx, MissingPermissions::CAMERA);
            return;
        }
        self.release_composer_key_focus(cx);
        self.photo_place = self.place_to_keep(cx);
        self.camera_page = Some(CameraPage { front: false, taking: false, pictures: 0 });
        self.ui.label(cx, ids!(camera_to)).set_text(cx, &chat_title(&self.roster_rows, &self.open_peer));
        self.ui.widget(cx, ids!(hub_view)).set_visible(cx, false);
        self.ui.widget(cx, ids!(camera_view)).set_visible(cx, true);
        // A computer has one camera.
        self.ui.widget(cx, ids!(camera_flip)).set_visible(cx, cfg!(target_os = "android"));
        self.start_camera(cx, false);
    }

    fn page_hides_chat(&self) -> bool {
        !self.page.is_empty() || self.chat_is_covered() || self.call_covers_app()
    }

    fn start_camera(&mut self, cx: &mut Cx, front: bool) {
        if let Some(page) = &mut self.camera_page {
            *page = CameraPage { front, taking: false, pictures: 0 };
        }
        photo_camera::open(front);
        self.ui.label(cx, ids!(camera_says)).set_text(cx, "…");
        self.ui.widget(cx, ids!(camera_picture)).set_visible(cx, false);
        self.ui.widget(cx, ids!(camera_view)).redraw(cx);
        let _ = cx.new_next_frame();
    }

    /// Once a frame while the page is open: the newest picture, and the photo when it is there.
    pub(crate) fn follow_camera(&mut self, cx: &mut Cx) {
        let Some(page) = &mut self.camera_page else {
            return;
        };
        let _ = cx.new_next_frame();
        match photo_camera::picture() {
            Some(Ok(picture)) => {
                page.pictures += 1;
                if page.pictures % LOOK_AT_SCREEN_EVERY == 0 {
                    photo_camera::look_at_screen();
                }
                let texture = rgba_to_bgra_texture(cx, picture.width, picture.height, &picture.rgba);
                self.ui.image(cx, ids!(camera_picture)).set_texture(cx, Some(texture));
                self.ui.widget(cx, ids!(camera_picture)).set_visible(cx, true);
                self.ui.label(cx, ids!(camera_says)).set_text(cx, "");
                self.ui.widget(cx, ids!(camera_view)).redraw(cx);
            }
            Some(Err(e)) => {
                self.ui.label(cx, ids!(camera_says)).set_text(cx, &i18n::shown_error(&e));
                self.ui.widget(cx, ids!(camera_view)).redraw(cx);
            }
            None => {}
        }
        match photo_camera::taken() {
            Some(Ok(path)) => {
                self.close_camera_page(cx);
                let to = self.open_peer.clone();
                self.look_at_photo(cx, to, path);
            }
            Some(Err(e)) => {
                self.close_camera_page(cx);
                self.show_chat_error(cx, e);
            }
            None => {}
        }
    }

    /// False when it was not open.
    pub(crate) fn close_camera_page(&mut self, cx: &mut Cx) -> bool {
        if self.camera_page.take().is_none() {
            return false;
        }
        photo_camera::close();
        self.ui.image(cx, ids!(camera_picture)).set_texture(cx, None);
        self.ui.widget(cx, ids!(camera_view)).set_visible(cx, false);
        self.ui.widget(cx, ids!(hub_view)).set_visible(cx, true);
        self.ui.redraw(cx);
        self.back_to_place(cx);
        true
    }

    pub(crate) fn on_camera_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(camera_button)).clicked(actions) {
            self.ask_for_camera_page(cx);
            return;
        }
        let Some(page) = &mut self.camera_page else {
            return;
        };
        if self.ui.button(cx, ids!(camera_close)).clicked(actions) {
            self.close_camera_page(cx);
        } else if self.ui.button(cx, ids!(camera_flip)).clicked(actions) {
            let front = !page.front;
            self.start_camera(cx, front);
        } else if self.ui.button(cx, ids!(camera_shutter)).clicked(actions) && page.pictures > 0 && !page.taking {
            page.taking = true;
            photo_camera::take(&self.namespace);
        }
    }

    /// After a draw: the button gives its room to a message that is being written.
    pub(crate) fn sync_camera_button(&mut self, cx: &mut Cx) {
        let shown = self.ui.text_input(cx, ids!(composer)).text().is_empty();
        let button = self.ui.widget(cx, ids!(camera_button));
        if button.visible() != shown {
            button.set_visible(cx, shown);
            self.ui.view(cx, ids!(chat_col)).redraw(cx);
        }
    }
}
