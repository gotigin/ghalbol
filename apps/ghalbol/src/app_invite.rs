//! The own invitation and that of a contact: the page with the QR picture, and the ways to give it to
//! somebody else. Android's share menu takes the picture and a message with the link together; a
//! computer copies or saves the picture.

use ghalbol_core::host;
use makepad_widgets::*;

use crate::App;
use crate::app_contact::given_name;
use crate::chat_helpers::*;
use crate::i18n;

pub(crate) const PAGE: &str = "invite";
/// The same for a contact, with the name in a field. What is chosen there goes out as `contact_words`.
pub(crate) const CONTACT_PAGE: &str = "share_contact";

/// Pages with the QR picture of an invitation.
pub(crate) fn is_page(page: &str) -> bool {
    matches!(page, PAGE | CONTACT_PAGE)
}

fn share_body(contact: &host::RosterEntry) -> String {
    i18n::trf("share_contact_body", &[("name", &contact.title)])
}

/// What somebody gets who is sent a contact: who it is, and the link on a line of its own.
fn contact_words(name: &str, link: &str) -> String {
    match name.trim() {
        "" => link.to_string(),
        name => format!("{name}\n{link}"),
    }
}

/// The page where the camera reads somebody's picture.
const SCAN_PAGE: &str = "scan";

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

    /// The link of the contact on the page, with the name as it stands in the field.
    fn contact_invitation(&self) -> Result<String, String> {
        host::invite_links(&self.sheet_peer, Some(&self.add_alias)).map(|(https, _)| https)
    }

    /// The link that the open page or tab is about.
    fn invitation(&self) -> Result<String, String> {
        if self.page == CONTACT_PAGE { self.contact_invitation() } else { self.own_invitation() }
    }

    /// "Share contact" of the open chat.
    pub(crate) fn open_share_contact(&mut self, cx: &mut Cx) {
        let Some(contact) = self.roster_entry_of(&self.open_peer) else {
            return;
        };
        let body = share_body(&contact);
        self.sheet_peer = contact.public_key_hex.clone();
        self.show_sheet(cx, CONTACT_PAGE, &i18n::tr("share_contact"), body, &i18n::tr("send_to"));
        // Back from "Send to…" finds the name as it was left there, not the one in the list.
        let left = self.shared_name.take().filter(|(peer, _)| self.history_suppress && *peer == contact.public_key_hex);
        self.add_alias = left.map_or_else(|| given_name(&contact), |(_, name)| name);
        self.ui.text_input(cx, ids!(contact_name_input)).set_text(cx, &self.add_alias);
        self.push_invite_texts(cx);
        if let Ok(link) = self.contact_invitation() {
            self.show_picture_of(cx, &link);
        }
    }

    /// After every letter of the name: the picture holds it, and "Copied" was about the one before.
    fn show_contact_picture(&mut self, cx: &mut Cx) {
        if self.page != CONTACT_PAGE {
            return;
        }
        let told = self.contact_invitation().map(|link| {
            self.show_picture_of(cx, &link);
            self.roster_entry_of(&self.sheet_peer).map(|c| share_body(&c)).unwrap_or_default()
        });
        self.show_invite_result(cx, told);
    }

    fn show_picture_of(&mut self, cx: &mut Cx, link: &str) {
        if let Some(png) = qr_png(link, ON_PAGE) {
            for picture in [ids!(invite_qr), ids!(invite_qr_beside)] {
                let _ = self.ui.image(cx, picture).load_png_from_data(cx, &png);
            }
        }
    }

    /// "Send to…": the contact as a message to people in this app.
    pub(crate) fn send_contact(&mut self, cx: &mut Cx) {
        match self.contact_invitation() {
            Ok(link) => {
                let text = contact_words(&self.add_alias, &link);
                self.shared_name = Some((self.sheet_peer.clone(), self.add_alias.clone()));
                self.ask_who_gets_contact(cx, self.sheet_peer.clone(), text);
            }
            Err(e) => self.show_invite_result(cx, Err(e)),
        }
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
        self.show_picture_of(cx, &link);
    }

    /// The width of the page, and where the picture stands. In a low window it is beside the page,
    /// as high as the window allows; on the page there would be room for a strip of it.
    /// The same for the camera's picture of "Scan QR".
    pub(crate) fn fit_sheet(&mut self, cx: &mut Cx) {
        let window_w = self.sheet_window_w();
        let DVec2 { x: wide, y: high } = self.sheet_room(cx);
        let side = if is_page(&self.page) && self.low_window() { side_beside_page(wide, high) } else { None };
        let scan = self.scan_room_beside(cx);
        self.ui.widget(cx, ids!(scan_beside)).set_visible(cx, scan.is_some());
        self.ui.widget(cx, ids!(scan_frame)).set_visible(cx, self.page == SCAN_PAGE && scan.is_none());
        // What stands beside the page, with its edge.
        let beside = side.map(|side| side + 2.0 * WHITE).or(scan.map(|room| room.x + 2.0 * SCAN_EDGE));
        self.ui.widget(cx, ids!(invite_beside)).set_visible(cx, side.is_some());
        self.ui.widget(cx, ids!(invite_card)).set_visible(cx, side.is_none());
        if let Some(mut sheet) = self.ui.view(cx, ids!(sheet_view)).borrow_mut() {
            sheet.layout.flow = if beside.is_some() { Flow::right() } else { Flow::Down };
            sheet.layout.spacing = if beside.is_some() { SHEET_SIDE } else { 0.0 };
        }
        let form = crate::app_shell::form_width(window_w);
        let form = beside.map_or(form, |beside| form.min(wide - beside - SHEET_SIDE));
        self.ui.view(cx, ids!(sheet_column)).set_walk(cx, Walk::new(Size::Fixed(form), Size::fill()));
        if let Some(side) = side
            && let Some(mut picture) = self.ui.image(cx, ids!(invite_qr_beside)).borrow_mut()
        {
            picture.walk.width = Size::Fixed(side);
            picture.walk.height = Size::Fixed(side);
        }
        // Until the camera's next picture brings its own shape.
        if let Some(room) = scan
            && let Some(mut picture) = self.ui.image(cx, ids!(scan_preview_beside)).borrow_mut()
        {
            let size = shape_within(room, dvec2(320.0, 240.0));
            picture.walk.width = Size::Fixed(size.x);
            picture.walk.height = Size::Fixed(size.y);
        }
    }

    fn sheet_window_w(&self) -> f64 {
        if self.window_w >= 1.0 { self.window_w } else { 1180.0 }
    }

    /// What a sheet has of the window, for itself and what stands beside it.
    fn sheet_room(&self, cx: &Cx) -> DVec2 {
        let edges = cx.display_context.safe_area_insets;
        dvec2(
            self.sheet_window_w() - edges.left - edges.right - 2.0 * SHEET_SIDE,
            self.window_height - edges.top - edges.bottom.max(self.keyboard_height) - SHEET_ENDS,
        )
    }

    /// The room for the camera's picture beside the page, in a low window.
    pub(crate) fn scan_room_beside(&self, cx: &Cx) -> Option<DVec2> {
        (self.page == SCAN_PAGE && self.low_window()).then(|| camera_beside_page(self.sheet_room(cx))).flatten()
    }

    /// The size that the picture should have and has not: nobody can scan one that is higher than
    /// the page.
    fn other_picture_side(&self, cx: &mut Cx) -> Option<Size> {
        let page = self.ui.widget(cx, ids!(sheet_scroll)).area().rect(cx).size.y;
        let side = Size::Fixed(side_on_page(page));
        let now = self.ui.image(cx, ids!(invite_qr)).borrow()?.walk.height;
        (is_page(&self.page) && page > 0.0 && now != side).then_some(side)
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
        let contact = self.page == CONTACT_PAGE;
        let has_name = !contact && self.session.is_some() && !host::local_display_name(&self.namespace).is_empty();
        for (id, show) in [
            (ids!(invite_name_box), has_name),
            (ids!(contact_name_box), contact),
            (ids!(invite_share_button), android),
            (ids!(other_app_button), android && contact),
            // On a computer it is the main button of the own invitation.
            (ids!(qr_link_button), android || contact),
            (ids!(qr_copy_button), !android),
            (ids!(qr_save_button), !android),
        ] {
            self.ui.widget(cx, id).set_visible(cx, show);
        }
    }

    pub(crate) fn push_invite_texts(&self, cx: &mut Cx) {
        for (id, key) in [
            (ids!(invite_share_button), "share"),
            (ids!(other_app_button), "other_app"),
            (ids!(qr_link_button), "copy_link"),
            (ids!(qr_copy_button), "copy_qr_picture"),
            (ids!(qr_save_button), "save_qr_picture"),
        ] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
        let name = i18n::tr("display_name");
        self.ui.text_input(cx, ids!(contact_name_input)).set_empty_text(cx, name);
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
        if let Some(name) = self.ui.text_input(cx, ids!(contact_name_input)).changed(actions) {
            self.add_alias = name;
            self.push_invite_texts(cx);
            self.show_contact_picture(cx);
        }
        if self.ui.button(cx, ids!(qr_link_button)).clicked(actions) {
            match self.copy_invitation_link(cx) {
                // The page keeps saying what the link does.
                Ok(told) if self.page == CONTACT_PAGE => self.ui.button(cx, ids!(qr_link_button)).set_text(cx, &told),
                copied => self.show_invite_result(cx, copied),
            }
        }
        #[cfg(target_os = "android")]
        {
            if self.ui.button(cx, ids!(other_app_button)).clicked(actions) {
                if let Err(e) = self.share_invitation() {
                    self.show_invite_result(cx, Err(e));
                }
            }
            if self.ui.button(cx, ids!(invite_share_button)).clicked(actions) {
                let note = self.share_invitation().err().map(|e| i18n::shown_error(&e));
                self.pane_note(cx, ids!(invite_note_lbl), &note.unwrap_or_default());
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            if self.ui.button(cx, ids!(qr_copy_button)).clicked(actions) {
                let copied = self
                    .invitation()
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
        let link = self.invitation()?;
        copy_to_clipboard(cx, &link)?;
        Ok(if self.page == CONTACT_PAGE {
            format!("\u{2713} {}", i18n::tr("copy_link"))
        } else {
            i18n::tr("msg_invitation_copied")
        })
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
        let link = self.invitation()?;
        let picture = qr_png(&link, FOR_OTHERS).ok_or(NO_PICTURE)?;
        let (title, message) = if self.page == CONTACT_PAGE {
            ("share_contact", contact_words(&self.add_alias, &link))
        } else {
            let name = host::name_in_invitation(&self.namespace);
            ("share", host::invitation_message(&link, name.as_deref()))
        };
        host::share_picture(&i18n::tr(title), &message, FILE_NAME, picture)
    }

    /// `None`: no place was chosen.
    #[cfg(not(target_os = "android"))]
    fn save_invitation_picture(&self) -> Option<Result<String, String>> {
        let picture = self
            .invitation()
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

/// White on each side of the picture, and what a sheet keeps free beside, above and below itself, as
/// in `splash_ui.rs`.
const WHITE: f64 = 18.0;
const SHEET_SIDE: f64 = 24.0;
const SHEET_ENDS: f64 = 20.0 + 16.0;
/// The dark edge around the camera's picture.
const SCAN_EDGE: f64 = 12.0;
/// A page beside a picture is at least this wide.
const PAGE_LEAST: f64 = 240.0;
/// Smaller than this, a camera no longer reads the picture.
const SMALLEST: f64 = 120.0;

/// The width of the picture beside the page, in a window with this much room. None where the page
/// or the picture would get too small.
fn side_beside_page(wide: f64, high: f64) -> Option<f64> {
    let side = (high - 2.0 * WHITE).min(wide - PAGE_LEAST - SHEET_SIDE - 2.0 * WHITE);
    (side >= SMALLEST).then(|| side.min(f64::from(ON_PAGE)).floor())
}

/// The room for the camera's picture beside the page, whichever shape it has. None as above.
fn camera_beside_page(sheet: DVec2) -> Option<DVec2> {
    let high = (sheet.y - 2.0 * SCAN_EDGE).min(320.0);
    let wide = (sheet.x - PAGE_LEAST - SHEET_SIDE - 2.0 * SCAN_EDGE).min(high * 4.0 / 3.0);
    (high.min(wide) >= SMALLEST).then(|| dvec2(wide.floor(), high.floor()))
}

/// The largest size of this shape that fits the room.
pub(crate) fn shape_within(room: DVec2, shape: DVec2) -> DVec2 {
    shape * (room.x / shape.x).min(room.y / shape.y)
}

/// The width of the picture on a page this high, with the white around it. Below the smallest, the
/// page scrolls.
fn side_on_page(page: f64) -> f64 {
    (page - 2.0 * WHITE).clamp(SMALLEST, f64::from(ON_PAGE)).floor()
}

const NO_PICTURE: &str = "The picture could not be made.";

#[cfg(not(target_os = "android"))]
fn qr_for_others(link: &str) -> Result<::image::GrayImage, String> {
    qr_picture(link, FOR_OTHERS).ok_or(NO_PICTURE.into())
}

#[cfg(test)]
mod tests {
    use super::{camera_beside_page, contact_words, shape_within, side_beside_page, side_on_page};
    use makepad_widgets::dvec2;
    use ghalbol_core::host;

    #[test]
    fn whoever_is_sent_a_contact_gets_name_and_key() {
        let key = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        for (typed, kept) in [(" Amina Müller & Söhne 😀 ", Some("Amina Müller & Söhne 😀")), ("", None)] {
            let (link, _) = host::invite_links(key, Some(typed)).unwrap();
            let words = contact_words(typed, &link);
            assert_eq!(host::invite_preview(&words).unwrap(), (key.into(), kept.map(str::to_string)));
        }
    }

    #[test]
    fn the_whole_picture_fits_on_a_low_page() {
        assert_eq!(side_on_page(700.0), 280.0);
        assert_eq!(side_on_page(190.5), 154.0);
        assert_eq!(side_on_page(40.0), 120.0);
    }

    #[test]
    fn the_whole_camera_picture_fits_beside_the_page() {
        for sheet in [dvec2(803.0, 301.0), dvec2(592.0, 276.0)] {
            let room = camera_beside_page(sheet).unwrap();
            for shape in [dvec2(480.0, 640.0), dvec2(640.0, 480.0), dvec2(1280.0, 720.0)] {
                let size = shape_within(room, shape);
                assert!(size.y + 24.0 <= sheet.y && size.x + 24.0 + 24.0 + 240.0 <= sheet.x, "{shape:?}");
                assert!((size.x / size.y - shape.x / shape.y).abs() < 0.001, "never stretched");
            }
        }
        assert!(camera_beside_page(dvec2(345.0, 500.0)).is_none(), "a narrow, low window");
    }

    #[test]
    fn a_phone_held_sideways_shows_a_large_picture_beside_the_page() {
        assert_eq!(side_beside_page(800.0, 301.0), Some(265.0));
        assert_eq!(side_beside_page(592.0, 276.0), Some(240.0));
        assert_eq!(side_beside_page(800.0, 500.0), Some(280.0), "never larger than usual");
        assert_eq!(side_beside_page(800.0, 100.0), None, "above the keyboard");
        assert_eq!(side_beside_page(345.0, 500.0), None, "a narrow, low window");
    }
}
