//! The own invitation: its page with the QR picture, and the ways to give it to somebody else.
//! Android's share menu takes the picture and a message with the link together; a computer copies or saves the picture.

use ghalbol_core::host;
use makepad_widgets::*;

use crate::App;
use crate::chat_helpers::*;
use crate::i18n;

pub(crate) const PAGE: &str = "invite";

/// Pixels on the page itself.
const ON_PAGE: u32 = 280;
/// A picture for others gets smaller on the way through other apps, or is printed.
const FOR_OTHERS: u32 = 1024;
const FILE_NAME: &str = "GhalBol-QR.png";

impl App {
    /// The https link of the own invitation, with the display name unless it was taken out.
    fn own_invitation(&self) -> Result<String, String> {
        let session = self.session.as_ref().ok_or("Unlock first")?;
        let name = host::name_in_invitation(&self.namespace);
        host::invite_links(&session.identity_wire, name.as_deref()).map(|(https, _)| https)
    }

    pub(crate) fn open_invite_page(&mut self, cx: &mut Cx) {
        let action = i18n::tr(if cfg!(target_os = "android") { "share" } else { "copy_link" });
        self.show_sheet(cx, PAGE, &i18n::tr("your_qr_invitation"), String::new(), &action);
        self.show_invite_buttons(cx);
        self.show_own_invitation(cx);
    }

    /// Link, picture and the switch for the name, as they are now.
    fn show_own_invitation(&mut self, cx: &mut Cx) {
        let link = self.own_invitation().unwrap_or_default();
        let name = host::local_display_name(&self.namespace);
        let switch = self.ui.check_box(cx, ids!(invite_name_switch));
        switch.set_text(&format!("{}: {name}", i18n::tr("display_name_title")));
        switch.set_active(cx, host::name_in_invitation(&self.namespace).is_some(), Animate::No);
        self.paste = link.clone();
        self.ui.text_input(cx, ids!(paste_input)).set_text(cx, &link);
        if let Some(png) = qr_png(&link, ON_PAGE) {
            let _ = self.ui.image(cx, ids!(invite_qr)).load_png_from_data(cx, &png);
        }
    }

    /// The size that the picture should have and has not: nobody can scan one that is higher than
    /// the page.
    fn other_picture_side(&self, cx: &mut Cx) -> Option<Size> {
        let page = self.ui.widget(cx, ids!(sheet_scroll)).area().rect(cx).size.y;
        let side = Size::Fixed(side_on_page(page));
        let now = self.ui.image(cx, ids!(invite_qr)).borrow()?.walk.height;
        (self.page == PAGE && page > 0.0 && now != side).then_some(side)
    }

    /// After a draw, which tells how high the page is. What is changed here would not be drawn.
    pub(crate) fn look_at_invite_picture(&mut self, cx: &mut Cx) {
        if self.other_picture_side(cx).is_some() {
            let _ = cx.new_next_frame();
        }
    }

    /// In the frame after it.
    pub(crate) fn fit_invite_picture(&mut self, cx: &mut Cx) {
        let Some(side) = self.other_picture_side(cx) else {
            return;
        };
        if let Some(mut picture) = self.ui.image(cx, ids!(invite_qr)).borrow_mut() {
            picture.walk.width = side;
            picture.walk.height = side;
        }
        self.ui.widget(cx, ids!(sheet_scroll)).redraw(cx);
    }

    /// Android has a share menu, a computer has not.
    pub(crate) fn show_invite_buttons(&self, cx: &mut Cx) {
        let android = cfg!(target_os = "android");
        let has_name = self.session.is_some() && !host::local_display_name(&self.namespace).is_empty();
        for (id, show) in [
            (ids!(invite_name_box), has_name),
            (ids!(invite_share_button), android),
            (ids!(qr_link_button), android),
            (ids!(qr_copy_button), !android),
            (ids!(qr_save_button), !android),
        ] {
            self.ui.widget(cx, id).set_visible(cx, show);
        }
    }

    pub(crate) fn push_invite_texts(&self, cx: &mut Cx) {
        for (id, key) in [
            (ids!(invite_share_button), "share"),
            (ids!(qr_link_button), "copy_link"),
            (ids!(qr_copy_button), "copy_qr_picture"),
            (ids!(qr_save_button), "save_qr_picture"),
        ] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
        self.show_invite_buttons(cx);
    }

    pub(crate) fn on_invite_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(invite_copy_button)).clicked(actions) {
            let copied = self.own_invitation().and_then(|link| copy_to_clipboard(cx, &link));
            let note = match copied {
                Ok(()) => i18n::tr("msg_invitation_copied_join"),
                Err(e) => i18n::shown_error(&e),
            };
            self.pane_note(cx, ids!(invite_note_lbl), &note);
        }
        if let Some(with) = self.ui.check_box(cx, ids!(invite_name_switch)).changed(actions) {
            let kept = host::set_name_in_invitation(&self.namespace, with);
            self.show_own_invitation(cx);
            self.show_invite_result(cx, kept.map(|()| String::new()));
        }
        #[cfg(target_os = "android")]
        {
            if self.ui.button(cx, ids!(invite_share_button)).clicked(actions) {
                let note = self.share_invitation().err().map(|e| i18n::shown_error(&e));
                self.pane_note(cx, ids!(invite_note_lbl), &note.unwrap_or_default());
            }
            if self.ui.button(cx, ids!(qr_link_button)).clicked(actions) {
                let copied = self.copy_invitation_link(cx);
                self.show_invite_result(cx, copied);
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            if self.ui.button(cx, ids!(qr_copy_button)).clicked(actions) {
                let copied = self
                    .own_invitation()
                    .and_then(|link| copy_picture_to_clipboard(&qr_for_others(&link)?))
                    .map(|()| i18n::tr("msg_qr_picture_copied"));
                self.show_invite_result(cx, copied);
            }
            if self.ui.button(cx, ids!(qr_save_button)).clicked(actions)
                && let Some(saved) = self.save_invitation_picture()
            {
                self.show_invite_result(cx, saved);
            }
        }
    }

    /// The main button of the page.
    pub(crate) fn invite_sheet_go(&mut self, cx: &mut Cx) {
        #[cfg(target_os = "android")]
        let done = self.share_invitation().map(|()| String::new());
        #[cfg(not(target_os = "android"))]
        let done = self.copy_invitation_link(cx);
        self.show_invite_result(cx, done);
    }

    fn copy_invitation_link(&self, cx: &mut Cx) -> Result<String, String> {
        let link = self.own_invitation()?;
        copy_to_clipboard(cx, &link).map(|()| i18n::tr("msg_invitation_copied"))
    }

    fn show_invite_result(&mut self, cx: &mut Cx, done: Result<String, String>) {
        let note = done.unwrap_or_else(|e| i18n::shown_error(&e));
        script_eval!(cx, {
            mod.state.sheet_body = #(note.clone())
            ui.sheet_copy.render()
        });
        self.sync_sheet_body_text(cx, &note);
    }

    #[cfg(target_os = "android")]
    fn share_invitation(&self) -> Result<(), String> {
        let link = self.own_invitation()?;
        let picture = qr_png(&link, FOR_OTHERS).ok_or(NO_PICTURE)?;
        let name = host::name_in_invitation(&self.namespace);
        let message = host::invitation_message(&link, name.as_deref());
        host::share_picture(&i18n::tr("share"), &message, FILE_NAME, picture)
    }

    /// `None`: no place was chosen.
    #[cfg(not(target_os = "android"))]
    fn save_invitation_picture(&self) -> Option<Result<String, String>> {
        let picture = self
            .own_invitation()
            .and_then(|link| qr_png(&link, FOR_OTHERS).ok_or(NO_PICTURE.into()));
        let picture = match picture {
            Ok(picture) => picture,
            Err(e) => return Some(Err(e)),
        };
        let mut place = rfd::FileDialog::new()
            .add_filter(i18n::tr("pictures"), &["png"])
            .set_file_name(FILE_NAME)
            .save_file()?;
        if place.extension().is_none() {
            // The dialog asked about replacing the name as typed, not about this one.
            let png = place.with_extension("png");
            if !png.exists() {
                place = png;
            }
        }
        let place = place.display().to_string();
        Some(
            host::write_picked_file(&place, &picture)
                .map(|()| i18n::trf("msg_saved_to", &[("path", &place)])),
        )
    }
}

/// The width of the picture on a page this high, with the white around it.
fn side_on_page(page: f64) -> f64 {
    const WHITE_AROUND: f64 = 36.0;
    // Smaller than this, a camera no longer reads it; then the page scrolls.
    const SMALLEST: f64 = 120.0;
    (page - WHITE_AROUND).clamp(SMALLEST, f64::from(ON_PAGE)).floor()
}

const NO_PICTURE: &str = "The picture could not be made.";

#[cfg(not(target_os = "android"))]
fn qr_for_others(link: &str) -> Result<::image::GrayImage, String> {
    qr_picture(link, FOR_OTHERS).ok_or(NO_PICTURE.into())
}

#[cfg(test)]
mod tests {
    use super::side_on_page;

    #[test]
    fn the_whole_picture_fits_on_a_low_page() {
        assert_eq!(side_on_page(700.0), 280.0);
        assert_eq!(side_on_page(190.5), 154.0);
        assert_eq!(side_on_page(40.0), 120.0);
    }
}
