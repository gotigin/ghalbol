//! What a person does with one message: hold it for options, swipe to answer, react, edit, pin,
//! delete.
use std::collections::HashSet;

use ghalbol_core::host::{self, ChatLine, FileAction, FileStanding, Quote};
use ghalbol_core::web_links;
use makepad_widgets::makepad_draw::text::selection::Cursor;
use makepad_widgets::makepad_platform::event::TouchState;
use makepad_widgets::*;

use crate::App;
use crate::chat_helpers::*;
use crate::chat_photo;
use crate::emoji_grid::*;
use crate::env_load::*;
use crate::i18n;
use crate::link_text::*;
use crate::voice_bar::*;

/// Offered above the options, the usual six.
const FACES: [&str; 6] = ["👍", "❤", "😂", "😮", "😢", "🙏"];
/// As one of the usual six is written there: the list of all emoji has a mark after the heart, and two
/// people who choose it mean the same.
fn face_of(emoji: &str) -> &str {
    FACES.into_iter().find(|face| *face == emoji.trim_end_matches('\u{FE0F}')).unwrap_or(emoji)
}

/// Sideways travel that answers a message, and the furthest a message moves with the finger.
const SWIPE_REPLY: f64 = 56.0;
const SWIPE_MAX: f64 = 72.0;

/// One painted message.
pub(crate) struct Row {
    id: String,
    kind: String,
    /// What was written below a photo or file, if anything, else the line that names it.
    text: String,
    has_caption: bool,
    /// Its content is on this device.
    is_here: bool,
    outgoing: bool,
    my_reaction: String,
    reply_to: String,
    edited: bool,
    unsigned: bool,
    /// Asks for our copy of the chat and has no answer yet.
    asks: bool,
    failed: bool,
    transfer: Option<FileStanding>,
    /// Other children of `chat_log` that belong to it.
    day_above: bool,
    reactions_below: bool,
}

impl Row {
    /// A message of the other person.
    pub(crate) fn inbound_text(&self) -> Option<&str> {
        (!self.outgoing).then_some(self.text.as_str())
    }

    pub(crate) fn new(line: &ChatLine, day_above: bool, reactions_below: bool) -> Self {
        Self {
            id: line.message_id.clone(),
            kind: line.kind.clone(),
            text: if line.caption.is_empty() { line.text.clone() } else { line.caption.clone() },
            has_caption: !line.caption.is_empty(),
            is_here: match line.kind.as_str() {
                "voice" => !line.audio_path.is_empty(),
                "attachment_offer" => !line.local_path.is_empty(),
                _ => !line.text.trim().is_empty(),
            },
            outgoing: line.outgoing,
            my_reaction: line.my_reaction.clone(),
            reply_to: line.reply_to.as_ref().map(|q| q.id.clone()).unwrap_or_default(),
            edited: !line.earlier.is_empty(),
            unsigned: line.unsigned,
            asks: line.question == Some(host::Question::Open) && !line.outgoing && !line.unsigned,
            failed: line.delivery == "failed",
            transfer: line.transfer,
            day_above,
            reactions_below,
        }
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    fn is_text(&self) -> bool {
        self.kind.is_empty() || self.kind == "text"
    }

    /// Still has content that can be answered, pinned or taken back.
    fn is_live(&self) -> bool {
        self.kind != "deleted" && self.kind != "call_event"
    }

    fn options(&self, pinned: bool) -> Vec<(&'static str, &'static str)> {
        let mut out = Vec::new();
        if self.is_live() {
            match self.transfer {
                Some(FileStanding::Moving(_) | FileStanding::Waiting(_) | FileStanding::NoDirectWay(_)) => {
                    out.extend([("file_pause", "pause"), ("file_cancel", "cancel")]);
                }
                Some(FileStanding::Paused(_) | FileStanding::PausedThere(_) | FileStanding::Failed) => {
                    out.extend([("file_resume", "resume"), ("file_cancel", "cancel")]);
                }
                // The other side still offers it. What we take back ourselves is gone for both.
                Some(FileStanding::Cancelled) if !self.outgoing => out.push(("file_resume", "resume")),
                Some(FileStanding::Cancelled | FileStanding::Gone) | None => {}
            }
            out.push(("reply", "reply"));
            if self.is_here {
                out.push(("forward", "forward"));
            }
            if self.is_text() || self.has_caption {
                out.push(("copy", "copy"));
            }
            // One that did not get through is sent again first.
            if self.is_text() && self.outgoing && !self.failed {
                out.push(("edit", "edit"));
            }
            out.push(if pinned { ("unpin", "unpin") } else { ("pin", "pin") });
        }
        out.push(("remove", "remove"));
        out
    }

    /// Asked after Remove: an erased message cannot come back.
    fn remove_options(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = vec![("delete_for_me", "delete_for_me")];
        if self.outgoing && self.is_live() {
            out.push(("delete_for_everyone", "delete_for_everyone"));
        }
        out
    }
}

/// The Font Awesome sign beside an option.
fn option_sign(action: &str) -> &'static str {
    match action {
        "file_pause" => "\u{f04c}",
        "file_resume" => "\u{f04b}",
        "file_cancel" => "\u{f00d}",
        "reply" => "\u{f3e5}",
        "forward" => "\u{f064}",
        "copy" | "copy_link" => "\u{f0c5}",
        "open_link" => "\u{f35d}",
        "join_link" => "\u{f234}",
        "edit" => "\u{f304}",
        "pin" | "unpin" => "\u{f08d}",
        "remove" | "delete_for_me" | "delete_for_everyone" => "\u{f1f8}",
        _ => "",
    }
}

/// What a tapped link offers. An invitation or a contact is added here, without a way through the browser.
fn link_options(link: &str) -> Vec<(&'static str, &'static str)> {
    let open = if host::invite_preview(link).is_ok() { ("join_link", "add_go") } else { ("open_link", "open") };
    vec![open, ("copy_link", "copy")]
}

/// What a transcript holds that was not painted before.
#[derive(Default)]
pub(crate) struct Fresh {
    pub(crate) count: usize,
    pub(crate) inbound: usize,
    /// One of them was sent from here.
    pub(crate) own: bool,
}

impl Fresh {
    /// Lines above the first painted one are older messages that were loaded, not new ones.
    pub(crate) fn of(painted: &[Row], lines: &[ChatLine]) -> Self {
        let known: HashSet<&str> = painted.iter().map(|r| r.id.as_str()).filter(|id| !id.is_empty()).collect();
        let start = lines.iter().position(|l| known.contains(l.message_id.as_str())).unwrap_or(0);
        let mut fresh = Self::default();
        for line in &lines[start..] {
            if line.message_id.is_empty() || known.contains(line.message_id.as_str()) {
                continue;
            }
            fresh.count += 1;
            if line.outgoing {
                fresh.own |= line.kind != "call_event";
            } else {
                fresh.inbound += 1;
            }
        }
        fresh
    }
}

/// An own message being edited, and what stood in the composer before.
pub(crate) struct Editing {
    pub(crate) id: String,
    pub(crate) draft: String,
}

/// Finger that may be answering a message.
pub(crate) struct Swipe {
    touch: u64,
    start: DVec2,
    row: usize,
    moving: bool,
}

pub(crate) struct Reveal {
    id: String,
    frames: u8,
    /// Bring it near the top, not only into sight.
    jump: bool,
}

/// Child of `chat_log` that shows message `row`; the first child is the status line.
fn child_of_row(rows: &[Row], row: usize) -> usize {
    let above: usize = rows[..row]
        .iter()
        .map(|r| 1 + usize::from(r.day_above) + usize::from(r.reactions_below))
        .sum();
    1 + above + usize::from(rows[row].day_above)
}

impl App {
    pub(crate) fn message_row(&self, id: &str) -> Option<usize> {
        self.chat_rows.iter().position(|r| !id.is_empty() && r.id == id)
    }

    pub(crate) fn row_rect(&self, cx: &mut Cx, row: usize) -> Option<Rect> {
        let log = self.ui.view(cx, ids!(chat_log));
        let inner = log.borrow_mut()?;
        let (_, child) = inner.children.get(child_of_row(&self.chat_rows, row))?;
        let rect = child.area().rect(cx);
        (rect.size.y > 0.0).then_some(rect)
    }

    fn row_at(&self, cx: &mut Cx, at: DVec2) -> Option<usize> {
        if !self.in_chat_log(cx, at) {
            return None;
        }
        (0..self.chat_rows.len())
            .find(|&row| self.row_rect(cx, row).is_some_and(|r| r.contains(at)))
            .filter(|&row| !self.chat_rows[row].id.is_empty())
    }

    pub(crate) fn in_chat_log(&self, cx: &mut Cx, at: DVec2) -> bool {
        self.page.is_empty()
            && !self.chat_is_covered()
            && !self.call_covers_app()
            && !self.call_holds_pointer(cx, at)
            && !self.ui_locked
            && !self.open_peer.is_empty()
            && self.ui.view(cx, ids!(chat_log)).area().rect(cx).contains(at)
            && !(self.newest_button.is_some()
                && self.ui.button(cx, ids!(newest_button)).area().rect(cx).contains(at))
    }

    /// Hold, right-click and swipe on a message. True when nothing else may see the event.
    pub(crate) fn message_pointer(&mut self, cx: &mut Cx, event: &Event) -> bool {
        self.chat_taken_hold_of(cx, event);
        match event {
            Event::LongPress(press) => {
                self.end_swipe(cx);
                if let Some(row) = self.row_at(cx, press.abs) {
                    self.open_message_menu(cx, row);
                }
                false
            }
            Event::MouseDown(mouse) => {
                if self.dismiss_message_menu(cx, mouse.abs) {
                    return true;
                }
                if mouse.button.is_secondary()
                    && let Some(row) = self.row_at(cx, mouse.abs)
                {
                    self.open_message_menu(cx, row);
                    return true;
                }
                if mouse.button.is_primary() {
                    self.tap_message(cx, mouse.abs);
                }
                false
            }
            Event::TouchUpdate(update) => {
                for touch in &update.touches {
                    match touch.state {
                        TouchState::Start => {
                            if self.dismiss_message_menu(cx, touch.abs) {
                                return true;
                            }
                            self.end_swipe(cx);
                            self.swipe = self
                                .row_at(cx, touch.abs)
                                .filter(|&row| !self.only_chat && self.chat_rows[row].is_live())
                                .filter(|&row| !self.drags_voice_note(cx, row, touch.abs))
                                .map(|row| Swipe { touch: touch.uid, start: touch.abs, row, moving: false });
                        }
                        TouchState::Move => self.move_swipe(cx, touch.uid, touch.abs),
                        TouchState::Stop => {
                            let Some(swipe) = self.swipe.take_if(|s| s.touch == touch.uid) else {
                                continue;
                            };
                            let travel = touch.abs - swipe.start;
                            self.shift_row(cx, swipe.row, 0.0);
                            if swipe.moving && travel.x > SWIPE_REPLY {
                                self.reply_to_row(cx, swipe.row);
                            } else if travel.length() < 5.0 && self.message_menu.is_empty() {
                                self.tap_message(cx, touch.abs);
                            }
                        }
                        TouchState::Stable => {}
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn move_swipe(&mut self, cx: &mut Cx, touch: u64, at: DVec2) {
        let Some(swipe) = self.swipe.as_mut().filter(|s| s.touch == touch) else {
            return;
        };
        let travel = at - swipe.start;
        if !swipe.moving {
            if travel.y.abs() > 10.0 || travel.x < -10.0 {
                // The chat is being scrolled.
                self.swipe = None;
                return;
            }
            swipe.moving = travel.x > 14.0;
        }
        if swipe.moving {
            let row = swipe.row;
            self.shift_row(cx, row, travel.x.clamp(0.0, SWIPE_MAX));
        }
    }

    fn end_swipe(&mut self, cx: &mut Cx) {
        if let Some(swipe) = self.swipe.take() {
            self.shift_row(cx, swipe.row, 0.0);
        }
    }

    /// Move a message sideways with the finger.
    fn shift_row(&mut self, cx: &mut Cx, row: usize, by: f64) {
        if row >= self.chat_rows.len() {
            return;
        }
        let log = self.ui.view(cx, ids!(chat_log));
        if let Some(inner) = log.borrow_mut()
            && let Some((_, child)) = inner.children.get(child_of_row(&self.chat_rows, row))
            && let Some(mut view) = child.borrow_mut::<View>()
        {
            view.layout.scroll.x = -by;
        }
        log.redraw(cx);
    }

    fn open_message_menu(&mut self, cx: &mut Cx, row: usize) {
        if self.only_chat {
            return;
        }
        self.release_composer_key_focus(cx);
        self.message_menu = self.chat_rows[row].id.clone();
        let words = match self.chat_rows[row].kind.as_str() {
            "deleted" => i18n::tr("msg_preview_deleted"),
            _ => i18n::shown_preview(&self.chat_rows[row].text.replace('\n', " ")),
        };
        self.ui.label(cx, ids!(message_words)).set_text(cx, &words);
        self.ui.widget(cx, ids!(message_unsigned)).set_visible(cx, self.chat_rows[row].unsigned);
        let pinned = self.pinned.as_ref().is_some_and(|p| p.id == self.message_menu);
        let live = self.chat_rows[row].is_live();
        let mine = self.chat_rows[row].my_reaction.clone();
        script_eval!(cx, {
            mod.state.message_faces = []
            true
        });
        for face in FACES.iter().filter(|_| live) {
            let on = if mine == *face { "1" } else { "0" };
            script_eval!(cx, {
                mod.state.message_faces.push({ text: #(*face) mine: #(on) })
                true
            });
        }
        self.ui.widget(cx, ids!(composer_bar)).set_visible(cx, false);
        self.ui.widget(cx, ids!(message_menu)).set_visible(cx, true);
        self.ui.widget(cx, ids!(message_told)).set_visible(cx, false);
        self.show_message_options(cx, self.chat_rows[row].options(pinned));
        self.reveal_message(cx, self.message_menu.clone(), false);
        self.ui.view(cx, ids!(chat_col)).redraw(cx);
    }

    fn show_message_options(&mut self, cx: &mut Cx, options: Vec<(&'static str, &'static str)>) {
        script_eval!(cx, {
            mod.state.message_options = []
            true
        });
        for (action, key) in options {
            let label = i18n::tr(key);
            let risky = if action.starts_with("delete") || action == "remove" { "1" } else { "0" };
            let sign = option_sign(action);
            script_eval!(cx, {
                mod.state.message_options.push({ action: #(action) sign: #(sign) label: #(label) risky: #(risky) })
                true
            });
        }
        script_eval!(cx, { ui.message_choices.render() });
        self.ui.view(cx, ids!(message_menu)).set_scroll_pos(cx, dvec2(0.0, 0.0));
    }

    /// False when no options were open.
    pub(crate) fn close_message_menu(&mut self, cx: &mut Cx) -> bool {
        self.tapped_link.clear();
        if std::mem::take(&mut self.message_menu).is_empty() {
            return false;
        }
        self.ui.widget(cx, ids!(message_menu)).set_visible(cx, false);
        self.ui.widget(cx, ids!(emoji_panel)).set_visible(cx, false);
        self.ui.widget(cx, ids!(composer_bar)).set_visible(cx, !self.writes_to_nobody());
        self.ui.view(cx, ids!(chat_col)).redraw(cx);
        true
    }

    /// A press on the chat closes the options and does nothing else.
    fn dismiss_message_menu(&mut self, cx: &mut Cx, at: DVec2) -> bool {
        !self.message_menu.is_empty() && self.in_chat_log(cx, at) && self.close_message_menu(cx)
    }

    /// The options are drawn by the script; a chosen one arrives as a count that moved.
    pub(crate) fn sync_message_option(&mut self, cx: &mut Cx) {
        let count = script_eval!(cx, { mod.state.option_gen });
        let count = splash_f64(cx, count);
        if count == self.seen_option {
            return;
        }
        self.seen_option = count;
        let option = script_eval!(cx, { mod.state.option });
        let option = splash_string(cx, option);
        let Some(row) = self.message_row(&self.message_menu) else {
            self.close_message_menu(cx);
            return;
        };
        if option == "remove" {
            script_eval!(cx, {
                mod.state.message_faces = []
                true
            });
            self.tell_what_removing_does(cx, row);
            self.show_message_options(cx, self.chat_rows[row].remove_options());
            return;
        }
        let link = std::mem::take(&mut self.tapped_link);
        if let Some(face) = option.strip_prefix("react") {
            self.react_with(cx, face);
            return;
        }
        if option == "more_faces" {
            self.ui.widget(cx, ids!(message_menu)).set_visible(cx, false);
            self.ui.widget(cx, ids!(emoji_panel)).set_visible(cx, true);
            self.ui.view(cx, ids!(emoji_scroll)).set_scroll_pos(cx, dvec2(0.0, 0.0));
            self.reveal_message(cx, self.message_menu.clone(), false);
            self.ui.view(cx, ids!(chat_col)).redraw(cx);
            return;
        }
        self.close_message_menu(cx);
        let (peer, id) = (self.open_peer.clone(), self.chat_rows[row].id.clone());
        let done = match option.as_str() {
            "reply" => {
                self.reply_to_row(cx, row);
                return;
            }
            "forward" => {
                self.ask_who_gets(cx, &id);
                return;
            }
            "edit" => {
                self.edit_row(cx, row);
                return;
            }
            "join_link" => {
                self.ask_to_join(cx, &link);
                return;
            }
            "open_link" => web_links::open(&link),
            "copy_link" => copy_to_clipboard(cx, &link),
            "copy" => copy_to_clipboard(cx, &self.chat_rows[row].text),
            "pin" | "unpin" => host::pin_message(&peer, &id, option == "pin"),
            "file_pause" => host::file_action(&id, FileAction::Pause),
            "file_resume" => host::file_action(&id, FileAction::Resume),
            "file_cancel" => host::file_action(&id, FileAction::Cancel),
            "delete_for_me" => host::delete_for_me(&peer, &id),
            "delete_for_everyone" => host::delete_for_everyone(&peer, &id),
            _ => return,
        };
        match done {
            Ok(()) => {
                let in_use = self.reply_to.as_ref().is_some_and(|q| q.id == id)
                    || self.editing.as_ref().is_some_and(|e| e.id == id);
                if option.starts_with("delete") && in_use {
                    self.set_reply(cx, None);
                }
                if option.starts_with("delete") && self.chat_rows.len() == 1 {
                    // An empty chat is right this time (see `keep_painted_transcript`).
                    self.chat_lines_len = 0;
                }
                self.refresh_transcript(cx);
            }
            Err(e) => self.show_chat_error(cx, e),
        }
    }

    pub(crate) fn on_emoji_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        for action in actions {
            match action.as_widget_action().map(|a| a.cast::<EmojiGridAction>()) {
                Some(EmojiGridAction::Kind(kind)) => {
                    self.ui.emoji_grid(cx, ids!(emoji_kinds)).show(cx, kind);
                    self.ui.emoji_grid(cx, ids!(emoji_grid)).show(cx, kind);
                    self.ui.view(cx, ids!(emoji_scroll)).set_scroll_pos(cx, dvec2(0.0, 0.0));
                }
                Some(EmojiGridAction::Chosen(emoji)) => self.react_with(cx, face_of(emoji)),
                _ => {}
            }
        }
    }

    fn react_with(&mut self, cx: &mut Cx, face: &str) {
        let Some(row) = self.message_row(&self.message_menu) else {
            self.close_message_menu(cx);
            return;
        };
        self.close_message_menu(cx);
        let row = &self.chat_rows[row];
        // The same face again takes it back.
        let face = if row.my_reaction == face { "" } else { face };
        match host::react(&self.open_peer, &row.id, face) {
            Ok(()) => self.refresh_transcript(cx),
            Err(e) => self.show_chat_error(cx, e),
        }
    }

    /// Whether the other person will know that something was deleted.
    fn tell_what_removing_does(&mut self, cx: &mut Cx, row: usize) {
        let row = &self.chat_rows[row];
        let shared = row.outgoing && row.is_live();
        if shared {
            let arrived = host::has_arrived(&self.open_peer, &row.id);
            let key = if arrived { "delete_arrived" } else { "delete_not_arrived" };
            let name = crate::chat_helpers::roster_title_for_key(&self.roster_rows, &self.open_peer)
                .unwrap_or_else(|| crate::short_key(&self.open_peer));
            let words = i18n::trf(key, &[("name", &name)]);
            self.ui.label(cx, ids!(message_told)).set_text(cx, &words);
        }
        self.ui.widget(cx, ids!(message_told)).set_visible(cx, shared);
    }

    /// Put the cursor into the message box. Behind the open menu the box is not drawn, and a field that
    /// is not drawn never hears that it has the cursor: the keyboard would keep what was typed last
    /// in another field, and put it into the message.
    fn focus_message_box(&mut self, cx: &mut Cx) {
        self.box_focus_in = 10;
        self.focus_drawn_message_box(cx);
    }

    /// Each frame, until the box is drawn again. Never for longer: the person may have gone on.
    pub(crate) fn focus_drawn_message_box(&mut self, cx: &mut Cx) {
        if self.box_focus_in == 0 {
            return;
        }
        self.box_focus_in -= 1;
        let composer = self.ui.text_input(cx, ids!(composer));
        if composer.area().is_valid(cx) {
            self.box_focus_in = 0;
            composer.set_key_focus(cx);
        } else if self.box_focus_in > 0 {
            let _ = cx.new_next_frame();
        }
    }

    fn reply_to_row(&mut self, cx: &mut Cx, row: usize) {
        let row = &self.chat_rows[row];
        let quote = Quote { id: row.id.clone(), text: row.text.replace('\n', " "), outgoing: row.outgoing };
        self.set_reply(cx, Some(quote));
        self.focus_message_box(cx);
    }

    fn edit_row(&mut self, cx: &mut Cx, row: usize) {
        self.set_reply(cx, None);
        let (id, text) = (self.chat_rows[row].id.clone(), self.chat_rows[row].text.clone());
        self.ui.label(cx, ids!(reply_who)).set_text(cx, &i18n::tr("edit"));
        self.ui.label(cx, ids!(reply_words)).set_text(cx, &text.replace('\n', " "));
        self.ui.widget(cx, ids!(reply_bar)).set_visible(cx, true);
        self.editing = Some(Editing { id, draft: self.ui.text_input(cx, ids!(composer)).text() });
        self.fill_composer(cx, text);
        self.focus_message_box(cx);
        self.ui.view(cx, ids!(chat_col)).redraw(cx);
    }

    fn fill_composer(&mut self, cx: &mut Cx, text: String) {
        let composer = self.ui.text_input(cx, ids!(composer));
        composer.set_text(cx, &text);
        let end = Cursor { index: text.len(), prefer_next_row: false };
        composer.set_cursor(cx, end, false);
        self.composer = text;
    }

    /// Choose the message that the next text answers, in place of one being edited. True when
    /// there was either before.
    pub(crate) fn set_reply(&mut self, cx: &mut Cx, quote: Option<Quote>) -> bool {
        let edited = self.editing.take().map(|e| self.fill_composer(cx, e.draft)).is_some();
        if let Some(quote) = &quote {
            let title = roster_title_for_key(&self.roster_rows, &self.open_peer)
                .unwrap_or_else(|| short_key(&self.open_peer));
            self.ui.label(cx, ids!(reply_who)).set_text(cx, &quote_author(quote, &title));
            self.ui.label(cx, ids!(reply_words)).set_text(cx, &i18n::shown_preview(&quote.text));
        }
        let show = quote.is_some();
        let before = std::mem::replace(&mut self.reply_to, quote).is_some() || edited;
        if show || before {
            self.ui.widget(cx, ids!(reply_bar)).set_visible(cx, show);
            self.ui.view(cx, ids!(chat_col)).redraw(cx);
        }
        before
    }

    pub(crate) fn on_message_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(reply_cancel_button)).clicked(actions) {
            self.set_reply(cx, None);
        }
        if self.ui.button(cx, ids!(newest_button)).clicked(actions) {
            self.show_newest(cx);
            self.sync_newest_button(cx);
        }
        if self.ui.button(cx, ids!(pinned_button)).clicked(actions)
            && let Some(pinned) = self.pinned.clone()
        {
            self.jump_to_message(cx, pinned.id);
        }
    }

    /// Lock and logout: message texts and photos leave the screens' memory.
    pub(crate) fn forget_messages(&mut self, cx: &mut Cx) {
        self.close_camera_page(cx);
        self.drop_files_to_send(cx);
        self.forward = None;
        chat_photo::forget_all();
        self.close_message_menu(cx);
        self.set_reply(cx, None);
        self.history_of.clear();
        self.show_pinned(cx, None);
        self.chat_rows.clear();
        self.ui.button(cx, ids!(pinned_button)).set_text(cx, "");
        for id in [ids!(message_words), ids!(reply_who), ids!(reply_words)] {
            self.ui.label(cx, id).set_text(cx, "");
        }
    }

    pub(crate) fn show_pinned(&mut self, cx: &mut Cx, pinned: Option<Quote>) {
        if pinned == self.pinned {
            return;
        }
        if let Some(quote) = &pinned {
            let text = format!("\u{f08d}   {}", i18n::shown_preview(&quote.text));
            self.ui.button(cx, ids!(pinned_button)).set_text(cx, &text);
        }
        self.ui.widget(cx, ids!(pinned_button)).set_visible(cx, pinned.is_some());
        self.ui.view(cx, ids!(chat_col)).redraw(cx);
        self.pinned = pinned;
    }

    /// Another chat is opened, or none: nothing of this one may stay.
    pub(crate) fn leave_messages(&mut self, cx: &mut Cx) {
        self.close_message_menu(cx);
        self.set_reply(cx, None);
        self.history_of.clear();
        self.show_pinned(cx, None);
        self.swipe = None;
        self.reveal = None;
        self.pin = None;
        self.held = None;
        self.chat_rows.clear();
        self.window_limit = 0;
        self.window_end = None;
        self.newest = None;
    }

    /// A tap on the quote in an answer goes to the message it quotes; one on an edited message
    /// shows its earlier versions, or puts them away, one on a question for old messages opens the
    /// page that answers it, one on "Not signed" says what that means, and one on a web address
    /// shows where it leads.
    fn tap_message(&mut self, cx: &mut Cx, at: DVec2) {
        let Some(row) = self.row_at(cx, at) else {
            return;
        };
        if !self.chat_rows[row].reply_to.is_empty() && self.in_part(cx, row, ids!(quote), at) {
            self.jump_to_message(cx, self.chat_rows[row].reply_to.clone());
        } else if self.chat_rows[row].unsigned && !self.chat_rows[row].is_text() {
            // Under a photo; a tap on the photo itself opens it.
            if self.in_part(cx, row, ids!(meta), at) {
                self.open_message_menu(cx, row);
            }
        } else if self.chat_rows[row].asks
            && (self.in_part(cx, row, ids!(main), at) || self.in_part(cx, row, ids!(meta), at))
        {
            self.open_question(cx, self.chat_rows[row].id.clone());
        } else if let Some(link) = self.link_in_row(cx, row, at) {
            self.show_link(cx, row, link);
        } else if (self.chat_rows[row].edited || self.chat_rows[row].unsigned)
            && (self.in_part(cx, row, ids!(main), at) || self.in_part(cx, row, ids!(meta), at))
        {
            self.toggle_history(cx, row);
        }
    }

    fn in_part(&self, cx: &mut Cx, row: usize, part: &[LiveId], at: DVec2) -> bool {
        self.ui.view(cx, ids!(chat_log)).borrow_mut().is_some_and(|inner| {
            inner
                .children
                .get(child_of_row(&self.chat_rows, row))
                .is_some_and(|(_, child)| child.widget(cx, part).area().rect(cx).contains(at))
        })
    }

    /// A finger there moves along the note instead of answering it.
    fn drags_voice_note(&self, cx: &mut Cx, row: usize, at: DVec2) -> bool {
        self.ui.view(cx, ids!(chat_log)).borrow_mut().is_some_and(|inner| {
            inner
                .children
                .get(child_of_row(&self.chat_rows, row))
                .is_some_and(|(_, child)| child.voice_bar(cx, ids!(bar)).drags_at(cx, at))
        })
    }

    fn link_in_row(&self, cx: &mut Cx, row: usize, at: DVec2) -> Option<String> {
        let log = self.ui.view(cx, ids!(chat_log));
        let body = log.borrow_mut()?.children.get(child_of_row(&self.chat_rows, row))?.1.link_text(cx, ids!(main.body));
        body.link_at(cx, at)
    }

    /// The words of a message can say anything, so the whole address is shown before it opens.
    fn show_link(&mut self, cx: &mut Cx, row: usize, link: String) {
        // Whoever holds the device for one chat only gets no browser.
        if self.only_chat {
            return;
        }
        self.open_message_menu(cx, row);
        script_eval!(cx, {
            mod.state.message_faces = []
            true
        });
        self.ui.widget(cx, ids!(message_unsigned)).set_visible(cx, false);
        self.ui.label(cx, ids!(message_told)).set_text(cx, &link);
        self.ui.widget(cx, ids!(message_told)).set_visible(cx, true);
        self.show_message_options(cx, link_options(&link));
        self.tapped_link = link;
    }

    fn toggle_history(&mut self, cx: &mut Cx, row: usize) {
        let id = self.chat_rows[row].id.clone();
        let place = if self.chat_log_near_bottom(cx) { None } else { self.chat_place(cx) };
        self.history_of = if self.history_of == id { String::new() } else { id };
        self.refresh_transcript(cx);
        match place {
            Some(place) => self.keep_place(cx, place),
            None => self.pin_chat_bottom(cx),
        }
    }

    /// A message that is not loaded is shown with the ones around it.
    pub(crate) fn jump_to_message(&mut self, cx: &mut Cx, id: String) {
        if self.message_row(&id).is_none() && (self.has_more || self.window_end.is_some()) {
            let was = (self.window_limit, self.window_end.clone());
            self.window_limit = 0;
            self.window_end = Some(host::WindowEnd { message_id: id.clone(), newer: 25 });
            self.refresh_transcript(cx);
            if self.message_row(&id).is_none() {
                // Removed since.
                (self.window_limit, self.window_end) = was;
                self.refresh_transcript(cx);
                return;
            }
        }
        self.pin = None;
        self.held = None;
        self.reveal_message(cx, id, true);
    }

    fn reveal_message(&mut self, cx: &mut Cx, id: String, jump: bool) {
        self.reveal = Some(Reveal { id, frames: 2, jump });
        self.ui.view(cx, ids!(chat_log)).redraw(cx);
        let _ = cx.new_next_frame();
    }

    /// Scroll once the new layout is known.
    pub(crate) fn apply_reveal(&mut self, cx: &mut Cx) {
        let Some(mut reveal) = self.reveal.take() else {
            return;
        };
        let log_rect = self.ui.view(cx, ids!(chat_log)).area().rect(cx);
        if let Some(row) = self.message_row(&reveal.id)
            && let Some(rect) = self.row_rect(cx, row)
        {
            let below = rect.pos.y + rect.size.y + 14.0 - (log_rect.pos.y + log_rect.size.y);
            let by = if reveal.jump { rect.pos.y - log_rect.pos.y - 64.0 } else { below.max(0.0) };
            if by != 0.0 {
                self.scroll_chat_by(cx, by);
            }
        }
        reveal.frames -= 1;
        if reveal.frames > 0 {
            self.reveal = Some(reveal);
            let _ = cx.new_next_frame();
        }
    }

    pub(crate) fn scroll_chat_by(&self, cx: &mut Cx, by: f64) {
        let log = self.ui.view(cx, ids!(chat_log));
        // The status line is the first child: how far it left its place is the scroll position.
        let top = log.area().rect(cx).pos.y + 16.0;
        let first = log.borrow().and_then(|inner| Some(inner.children.first()?.1.area().rect(cx).pos.y));
        let now = top - first.unwrap_or(top);
        log.set_scroll_pos(cx, dvec2(0.0, (now + by).max(0.0)));
        log.redraw(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, outgoing: bool, day_above: bool, reactions_below: bool) -> Row {
        Row {
            id: "m".into(),
            kind: kind.into(),
            text: String::new(),
            has_caption: false,
            is_here: true,
            outgoing,
            my_reaction: String::new(),
            reply_to: String::new(),
            edited: false,
            failed: false,
            transfer: None,
            unsigned: false,
            asks: false,
            day_above,
            reactions_below,
        }
    }

    #[test]
    fn row_is_found_past_day_marks_and_reactions() {
        let rows = [
            row("text", true, true, true),
            row("text", true, false, false),
            row("text", true, true, false),
        ];
        let found: Vec<usize> = (0..3).map(|i| child_of_row(&rows, i)).collect();
        // 0 status, 1 day, 2 message, 3 reactions, 4 message, 5 day, 6 message
        assert_eq!(found, [2, 4, 6]);
    }

    #[test]
    fn new_messages_are_told_from_older_ones_that_were_loaded() {
        let line = |id: &str, outgoing: bool, kind: &str| ChatLine {
            outgoing,
            text: String::new(),
            delivery: String::new(),
            kind: kind.into(),
            duration_ms: 0,
            audio_path: String::new(),
            local_path: String::new(),
            message_id: id.into(),
            size_bytes: 0,
            caption: String::new(),
            reply_to: None,
            my_reaction: String::new(),
            their_reaction: String::new(),
            photo: String::new(),
            at_ms: 0,
            edited_ms: 0,
            unsigned: false,
            transfer: None,
            question: None,
            earlier: Vec::new(),
            resend_id: String::new(),
        };
        let painted = [row("text", false, false, false)];
        let told = |lines: &[ChatLine]| {
            let f = Fresh::of(&painted, lines);
            (f.count, f.inbound, f.own)
        };
        let m = || line("m", false, "text");
        assert_eq!(told(&[line("old", true, "text"), m()]), (0, 0, false));
        assert_eq!(told(&[m(), line("a", false, "text"), line("b", false, "voice")]), (2, 2, false));
        assert_eq!(told(&[m(), line("a", true, "attachment_offer")]), (1, 0, true));
        assert_eq!(told(&[m(), line("a", true, "call_event")]), (1, 0, false));
    }

    #[test]
    fn only_our_own_message_can_be_deleted_for_everyone() {
        let offers = |r: Row| r.remove_options().iter().any(|(a, _)| *a == "delete_for_everyone");
        assert!(offers(row("text", true, false, false)));
        assert!(offers(row("voice", true, false, false)));
        assert!(!offers(row("text", false, false, false)));
        assert!(!offers(row("deleted", true, false, false)));
        assert!(!offers(row("call_event", true, false, false)));
    }

    #[test]
    fn only_our_own_text_that_got_through_can_be_edited() {
        let offers = |r: Row| r.options(false).contains(&("edit", "edit"));
        assert!(offers(row("text", true, false, false)));
        assert!(!offers(row("text", false, false, false)));
        assert!(!offers(row("voice", true, false, false)));
        assert!(!offers(row("deleted", true, false, false)));
        assert!(!offers(Row { failed: true, ..row("text", true, false, false) }));
    }

    #[test]
    fn a_deleted_message_can_only_be_removed() {
        assert_eq!(row("deleted", false, false, false).options(false), [("remove", "remove")]);
    }

    #[test]
    fn an_invitation_in_a_message_is_added_here() {
        let key = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
        let first = |link: &str| link_options(link)[0].0;
        let (link, _) = host::invite_links(key, Some("Ada L")).unwrap();
        // As it comes out of the words of a message.
        let found = web_links::find(&format!("Ada L\n{link}"));
        assert_eq!(first(&found[0].url), "join_link");
        assert_eq!(first("https://ghalbol.com/privacy"), "open_link");
        assert_eq!(first(&format!("https://example.com/connect/{key}")), "open_link");
        assert!(["join_link", "open_link", "copy_link"].iter().all(|a| !option_sign(a).is_empty()));
    }

    #[test]
    fn every_option_has_a_sign() {
        let transfers = [None, Some(FileStanding::Moving(1)), Some(FileStanding::Paused(1)), Some(FileStanding::Cancelled)];
        for transfer in transfers {
            for pinned in [true, false] {
                let row = Row { transfer, ..row("text", true, false, false) };
                for (action, _) in row.options(pinned).into_iter().chain(row.remove_options()) {
                    assert_ne!(option_sign(action), "", "{action}");
                }
            }
        }
    }
}
