//! The page before sending: what was picked, each with its own caption.
//!
//! On Android a picked file is first kept encrypted in the app's own storage, off the UI thread.
//! What is not sent after all is removed again. The page and its captions do not outlive a lock.

use ghalbol_core::{host, photo};
use makepad_widgets::*;

use crate::{App, i18n, splash_f64, splash_string};
use crate::chat_helpers::*;
use crate::chat_photo::{ChatPhoto, ChatPhotoAction};

struct Item {
    path: String,
    name: String,
    size: u64,
    photo: bool,
    caption: String,
}

impl Item {
    fn new(path: String) -> Option<Self> {
        let (name, size) = host::file_to_send(&path)?;
        Some(Self { photo: photo::is_photo_name(&name), path, name, size, caption: String::new() })
    }
}

/// Never empty while it is on screen, except when the first file is still being kept.
#[derive(Default)]
pub(crate) struct FilesToSend {
    /// One person, or several for files that another app shared.
    to: Vec<String>,
    /// Text that was shared with the files: the caption of the first one.
    words: String,
    items: Vec<Item>,
    at: usize,
    /// Android: picked files that are not kept yet.
    waiting: usize,
    /// Tells the answers for this page from those for an earlier one.
    #[cfg(target_os = "android")]
    round: u64,
}

impl FilesToSend {
    pub(crate) fn are_several(&self) -> bool {
        self.items.len() > 1
    }

    /// False when it is there already.
    fn add(&mut self, mut item: Item) -> bool {
        let new = self.items.iter().all(|i| i.path != item.path);
        if new {
            if !self.words.is_empty() {
                item.caption = std::mem::take(&mut self.words);
            }
            self.items.push(item);
        }
        new
    }

    /// Take out the one on screen; the next one takes its place, or the last.
    fn remove(&mut self) -> Option<Item> {
        if self.at >= self.items.len() {
            return None;
        }
        let gone = self.items.remove(self.at);
        self.at = self.at.min(self.items.len().saturating_sub(1));
        Some(gone)
    }

    /// Name or place among several, and size.
    fn note(&self) -> String {
        let mut parts = Vec::new();
        if let Some(item) = self.items.get(self.at) {
            if self.items.len() + self.waiting > 1 {
                parts.push(format!("{} / {}", self.at + 1, self.items.len() + self.waiting));
            }
            parts.push(format_bytes(item.size));
        }
        if self.waiting > 0 {
            parts.push("…".into());
        }
        parts.retain(|p| !p.is_empty());
        parts.join(" · ")
    }
}

/// Remove what was kept for sending. A file that is sent from where it lies stays there.
fn drop_kept(namespace: &str, item: &Item) {
    host::drop_picked_file(namespace, &item.path);
}

/// What fits into a caption, cut between two letters.
fn caption_that_fits(text: &str) -> &str {
    &text[..text.floor_char_boundary(host::MAX_CAPTION_BYTES)]
}

/// The page of a window that Android closed, and the account it belongs to.
#[cfg(target_os = "android")]
fn left_page() -> std::sync::MutexGuard<'static, Option<(String, FilesToSend)>> {
    static LEFT: std::sync::Mutex<Option<(String, FilesToSend)>> = std::sync::Mutex::new(None);
    LEFT.lock().unwrap_or_else(|p| p.into_inner())
}

impl App {
    /// A photo, the camera or the page before sending lies over the chat.
    pub(crate) fn chat_is_covered(&self) -> bool {
        !self.open_photo.is_empty() || self.files_to_send.is_some() || self.camera_page.is_some()
    }

    /// Ask for photos and files for `to`: the open chat, or everybody the page before sending is for.
    pub(crate) fn pick_files_to_send(&mut self, cx: &mut Cx, to: Vec<String>) {
        #[cfg(target_os = "android")]
        android_pick::pick_attachment(cx, self.account_key(), to);
        #[cfg(not(target_os = "android"))]
        if let Some(paths) = rfd::FileDialog::new().pick_files() {
            let paths = paths.iter().map(|p| p.display().to_string()).collect();
            self.open_files_to_send(cx, to);
            self.add_files_to_send(cx, paths);
        }
    }

    /// The photo that was just taken, encrypted at `path`.
    pub(crate) fn look_at_photo(&mut self, cx: &mut Cx, to: String, path: String) {
        self.open_files_to_send(cx, vec![to]);
        if let (Some(files), Some(item)) = (&mut self.files_to_send, Item::new(path)) {
            files.add(item);
        }
        self.paint_files_to_send(cx);
    }

    /// Files that another app shared, with the text beside them, before they go to `to`.
    pub(crate) fn look_at_shared_files(&mut self, cx: &mut Cx, to: Vec<String>, files: Vec<String>, words: &str) {
        self.open_files_to_send(cx, to);
        if let Some(page) = &mut self.files_to_send {
            page.words = caption_that_fits(words).to_string();
        }
        self.add_files_to_send(cx, files);
    }

    #[cfg(not(target_os = "android"))]
    fn add_files_to_send(&mut self, cx: &mut Cx, paths: Vec<String>) {
        let Some(files) = &mut self.files_to_send else {
            return;
        };
        let before = files.items.len();
        let mut lost = false;
        for path in paths {
            match Item::new(path) {
                Some(item) => {
                    files.add(item);
                }
                None => lost = true,
            }
        }
        if files.items.len() > before {
            files.at = before;
        }
        self.paint_files_to_send(cx);
        if lost {
            self.say_file_is_lost(cx);
        }
    }

    /// A picked file cannot be read. Over the page if other files are left on it.
    fn say_file_is_lost(&mut self, cx: &mut Cx) {
        if self.files_to_send.as_ref().is_some_and(|f| f.items.is_empty() && f.waiting == 0) {
            self.drop_files_to_send(cx);
        }
        if self.files_to_send.is_some() {
            self.ui.label(cx, ids!(send_files_note)).set_text(cx, &i18n::tr("err_file"));
        } else {
            self.show_chat_error(cx, i18n::tr("err_file"));
        }
    }

    fn open_files_to_send(&mut self, cx: &mut Cx, to: Vec<String>) {
        if self.files_to_send.is_some() {
            return;
        }
        self.release_composer_key_focus(cx);
        self.photo_place = self.place_to_keep(cx);
        let names: Vec<_> = to.iter().map(|peer| chat_title(&self.roster_rows, peer)).collect();
        self.files_to_send = Some(FilesToSend {
            to,
            #[cfg(target_os = "android")]
            round: crate::bg_jobs::next_round(),
            ..Default::default()
        });
        self.ui.label(cx, ids!(send_files_to)).set_text(cx, &names.join(", "));
        self.show_files_to_send(cx, "hub");
    }

    /// The page stands in front of the chat it belongs to and stays while a call covers both.
    pub(crate) fn show_files_to_send(&mut self, cx: &mut Cx, screen: &str) {
        let shown = self.files_to_send.is_some() && screen == "hub";
        if shown {
            self.ui.widget(cx, ids!(hub_view)).set_visible(cx, false);
        }
        self.ui.widget(cx, ids!(send_files_view)).set_visible(cx, shown);
        if shown {
            self.ui.widget(cx, ids!(send_files_view)).redraw(cx);
        }
    }

    #[cfg(target_os = "android")]
    fn account_key(&self) -> String {
        self.session.as_ref().map(|s| s.public_key_hex.clone()).unwrap_or_default()
    }

    /// Android: keep what the system's dialog gave access to, and show it in the chat it was chosen
    /// for. It waits while something else has to be done first, such as the password. Nothing is sent.
    #[cfg(target_os = "android")]
    pub(crate) fn take_picked_files(&mut self, cx: &mut Cx) {
        let mut waiting = android_pick::files_for();
        if waiting.as_ref().is_none_or(|f| f.picked.is_empty()) || self.must_choose_copies || self.call_open {
            return;
        }
        let Some(files) = waiting.take_if(|f| {
            let chat_is_open = matches!(f.to.as_slice(), [peer] if peer_public_key_eq(peer, &self.open_peer));
            self.files_to_send.as_ref().map_or(!self.only_chat || chat_is_open, |page| page.to == f.to)
        }) else {
            return;
        };
        drop(waiting);
        // Another account was opened instead.
        if files.account != self.account_key() {
            return;
        }
        if self.files_to_send.is_none() {
            self.go_to_chat_of(cx, &files.to);
            self.open_files_to_send(cx, files.to);
        }
        self.add_files_to_send(cx, files.picked);
    }

    /// The page before sending stands in front of its chat.
    #[cfg(target_os = "android")]
    fn go_to_chat_of(&mut self, cx: &mut Cx, to: &[String]) {
        if !self.page.is_empty() {
            self.close_sheet(cx);
        }
        if let [peer] = to
            && !peer_public_key_eq(peer, &self.open_peer)
        {
            self.open_joined_peer_chat(cx, peer);
        }
    }

    /// Android closes this window and makes a new one: the page goes on there, with its captions.
    #[cfg(target_os = "android")]
    pub(crate) fn leave_page_to_next_window(&mut self) {
        if let Some(files) = self.files_to_send.take() {
            *left_page() = Some((self.account_key(), files));
        }
    }

    #[cfg(target_os = "android")]
    pub(crate) fn show_page_of_window_before(&mut self, cx: &mut Cx) {
        let Some((account, files)) = left_page().take() else {
            return;
        };
        if account != self.account_key() {
            return;
        }
        self.go_to_chat_of(cx, &files.to);
        self.open_files_to_send(cx, files.to.clone());
        self.files_to_send = Some(files);
        self.paint_files_to_send(cx);
    }

    /// The page does not outlive a lock.
    #[cfg(target_os = "android")]
    pub(crate) fn forget_page_of_window_before(&mut self) {
        let Some((_, files)) = left_page().take() else {
            return;
        };
        for item in files.items {
            drop_kept(&self.namespace, &item);
        }
    }

    #[cfg(target_os = "android")]
    fn add_files_to_send(&mut self, cx: &mut Cx, picked: Vec<String>) {
        if let Some(files) = &mut self.files_to_send {
            files.waiting += picked.len();
            crate::bg_jobs::keep_picked_files(self.namespace.clone(), files.round, picked);
        }
        self.paint_files_to_send(cx);
    }

    /// Android: files that are kept by now.
    #[cfg(target_os = "android")]
    pub(crate) fn take_kept_files(&mut self, cx: &mut Cx) {
        for (round, kept) in crate::bg_jobs::take_kept_files() {
            let Some(files) = self.files_to_send.as_mut().filter(|f| f.round == round) else {
                // The page was closed meanwhile.
                if let Ok(path) = kept {
                    host::drop_picked_file(&self.namespace, &path);
                }
                continue;
            };
            files.waiting = files.waiting.saturating_sub(1);
            let item = kept.ok().and_then(Item::new);
            let lost = item.is_none();
            if let Some(item) = item {
                files.add(item);
            }
            self.paint_files_to_send(cx);
            if lost {
                self.say_file_is_lost(cx);
            }
        }
    }

    fn paint_files_to_send(&mut self, cx: &mut Cx) {
        let Some(files) = &self.files_to_send else {
            return;
        };
        let item = files.items.get(files.at);
        let photo = item.is_some_and(|i| i.photo);
        let (path, name, caption) = item
            .map(|i| (i.path.clone(), i.name.clone(), i.caption.clone()))
            .unwrap_or_default();
        self.ui.label(cx, ids!(send_files_note)).set_text(cx, &files.note());
        self.ui.label(cx, ids!(send_files_name)).set_text(cx, &name);
        if let Some(mut picture) = self.ui.widget(cx, ids!(send_files_photo)).borrow_mut::<ChatPhoto>() {
            picture.show(cx, if photo { &path } else { "" });
        }
        for (id, shown) in [
            (ids!(send_files_photo), photo),
            (ids!(send_files_card), !photo),
            (ids!(send_files_strip), files.are_several() && !self.cramped),
            (ids!(send_files_remove), files.are_several()),
            (ids!(send_files_go), item.is_some() && files.waiting == 0),
        ] {
            self.ui.widget(cx, id).set_visible(cx, shown);
        }
        let field = self.ui.text_input(cx, ids!(send_files_caption));
        if field.text() != caption {
            field.set_text(cx, &caption);
        }
        script_eval!(cx, {
            mod.state.send_files = []
            true
        });
        for (i, item) in files.items.iter().enumerate() {
            let (path, photo, on) = (item.path.clone(), item.photo, i == files.at);
            script_eval!(cx, {
                mod.state.send_files.push({ path: #(path) photo: #(photo) on: #(on) })
                true
            });
        }
        script_eval!(cx, { ui.send_files_row.render() });
        self.ui.widget(cx, ids!(send_files_view)).redraw(cx);
    }

    /// One of the row was tapped.
    pub(crate) fn look_at_file_to_send(&mut self, cx: &mut Cx, path: &str) {
        if let Some(files) = &mut self.files_to_send
            && let Some(at) = files.items.iter().position(|i| i.path == path)
            && at != files.at
        {
            files.at = at;
            self.paint_files_to_send(cx);
        }
    }

    /// Close the page and remove what was kept for it. False when it was not open.
    pub(crate) fn drop_files_to_send(&mut self, cx: &mut Cx) -> bool {
        let Some(files) = self.close_files_to_send(cx) else {
            return false;
        };
        for item in files.items {
            drop_kept(&self.namespace, &item);
        }
        true
    }

    fn close_files_to_send(&mut self, cx: &mut Cx) -> Option<FilesToSend> {
        let files = self.files_to_send.take()?;
        self.release_caption(cx);
        self.ui.text_input(cx, ids!(send_files_caption)).set_text(cx, "");
        script_eval!(cx, {
            mod.state.send_files = []
            ui.send_files_row.render()
        });
        if self.ui.widget(cx, ids!(send_files_view)).visible() {
            self.ui.widget(cx, ids!(send_files_view)).set_visible(cx, false);
            self.ui.widget(cx, ids!(hub_view)).set_visible(cx, true);
            self.ui.redraw(cx);
        }
        self.back_to_place(cx);
        Some(files)
    }

    pub(crate) fn release_caption(&mut self, cx: &mut Cx) {
        if cx.has_key_focus(self.ui.text_input(cx, ids!(send_files_caption)).area()) {
            Self::close_keyboard(cx);
        }
    }

    pub(crate) fn on_files_to_send_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let Some(files) = &mut self.files_to_send else {
            return;
        };
        let field = self.ui.text_input(cx, ids!(send_files_caption));
        if let Some(text) = field.changed(actions).or_else(|| field.returned(actions).map(|(t, _)| t)) {
            let fits = caption_that_fits(&text);
            if fits.len() < text.len() {
                field.set_text(cx, fits);
            }
            if let Some(item) = files.items.get_mut(files.at) {
                item.caption = fits.to_string();
            }
        }
        for action in actions {
            if let Some(action) = action.as_widget_action()
                && let ChatPhotoAction::Swiped { next } = action.cast()
                && self.open_photo.is_empty()
            {
                let at = if next { files.at + 1 } else { files.at.wrapping_sub(1) };
                if at < files.items.len() {
                    files.at = at;
                    self.paint_files_to_send(cx);
                }
                return;
            }
        }
        if self.ui.button(cx, ids!(send_files_close)).clicked(actions) {
            self.drop_files_to_send(cx);
        } else if self.ui.button(cx, ids!(send_files_remove)).clicked(actions) {
            if let Some(item) = files.remove() {
                drop_kept(&self.namespace, &item);
            }
            self.paint_files_to_send(cx);
        } else if self.ui.button(cx, ids!(send_files_add)).clicked(actions) {
            let to = files.to.clone();
            self.pick_files_to_send(cx, to);
        } else if self.ui.button(cx, ids!(send_files_go)).pressed(actions) || field.returned(actions).is_some() {
            self.send_files(cx);
        }
    }

    /// The button of a file without a picture sets this in its script.
    pub(crate) fn sync_file_to_send(&mut self, cx: &mut Cx) {
        let tapped = script_eval!(cx, { mod.state.send_file_gen });
        let tapped = splash_f64(cx, tapped);
        if tapped == self.seen_send_file || tapped == 0.0 {
            return;
        }
        self.seen_send_file = tapped;
        let path = script_eval!(cx, { mod.state.send_file });
        let path = splash_string(cx, path);
        self.look_at_file_to_send(cx, &path);
    }

    fn send_files(&mut self, cx: &mut Cx) {
        if self.files_to_send.as_ref().is_none_or(|f| f.waiting > 0 || f.items.is_empty()) {
            return;
        }
        let Some(files) = self.close_files_to_send(cx) else {
            return;
        };
        // One after the other, so that they arrive in this order.
        crate::bg_jobs::send_off("msg_file_queued", move || {
            let mut sent = Ok(());
            for item in &files.items {
                sent = sent.and(host::send_attachment_to(&files.to, &item.path, item.caption.trim()));
            }
            sent
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> Item {
        Item { path: name.into(), name: name.into(), size: 2000, photo: true, caption: String::new() }
    }

    #[test]
    fn a_file_is_added_once_and_removing_keeps_a_neighbour_in_sight() {
        let mut files = FilesToSend::default();
        assert!(files.add(item("a")) && files.add(item("b")) && files.add(item("c")));
        assert!(!files.add(item("b")));
        files.at = 1;
        assert_eq!(files.note(), "2 / 3 · 2.0 KB");
        assert_eq!(files.remove().map(|i| i.name).as_deref(), Some("b"));
        assert_eq!(files.items[files.at].name, "c");
        files.remove();
        assert_eq!((files.items[files.at].name.as_str(), files.note().as_str()), ("a", "2.0 KB"));
        files.remove();
        assert!(files.remove().is_none());
    }

    #[test]
    fn a_shared_text_becomes_the_caption_of_the_first_file() {
        let mut files = FilesToSend { words: "Tea at five".into(), ..Default::default() };
        files.add(item("a"));
        files.add(item("b"));
        assert_eq!([files.items[0].caption.as_str(), files.items[1].caption.as_str()], ["Tea at five", ""]);
    }

    #[test]
    fn a_long_caption_is_cut_between_letters() {
        let long = "न".repeat(2000);
        let fits = caption_that_fits(&long);
        assert!(fits.len() <= host::MAX_CAPTION_BYTES && fits.len() > host::MAX_CAPTION_BYTES - 3);
        assert_eq!(caption_that_fits("tea"), "tea");
    }
}
