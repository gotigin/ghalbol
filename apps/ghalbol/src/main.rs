//! Makepad 2 desktop shell. Product logic stays in `ghalbol_core::host`.
//!
//! Splash uses `script_mod!` (Makepad 2).

// Production Windows exe opens without a console window (`build.rs` sets the cfg).
#![cfg_attr(all(windows, ghalbol_hide_console), windows_subsystem = "windows")]

pub use makepad_widgets;

mod i18n;
mod look;
mod splash_faces;
mod splash_ui;
mod chat_photo;
mod bubble_foot;
mod call_button;
mod call_stage;
mod chat_helpers;
mod chat_scroll;
mod field_room;
mod hub_history;
mod env_load;
mod bg_jobs;
mod app_account_block;
mod app_accounts;
mod app_actions;
mod app_ask_password;
mod app_call;
mod app_camera;
mod app_chat;
mod app_chat_list;
mod app_key_file;
mod app_categories;
mod app_contacts_file;
mod app_copies;
mod app_contact;
mod app_fingerprint;
mod app_forward;
mod app_help;
mod app_write;
mod app_invite;
mod app_live;
mod app_message;
mod app_old_messages;
mod app_only_chat;
mod app_open_room;
mod app_search;
mod app_send_files;
mod app_shell;
mod app_sounds;
mod app_voice_note;
mod page_drag;
mod link_text;
mod list_parts;
mod low_window;
mod menu_row;
mod nav_bar;
mod pane_divider;
mod rail;
mod voice_bar;
mod emoji_grid;
#[cfg(test)]
mod word_room;

use app_write::Letter;
use crate::nav_bar::NavBarWidgetRefExt;
use std::collections::HashMap;
use makepad_widgets::*;

use ghalbol_core::host::{self, MissingPermissions, UnlockedSession};
use ghalbol_core::self_update::Stage;
use app_call::{AfterQuestion, CallScreen};
use app_chat_list::ListFilter;
use list_parts::Lists;
use app_categories::Categories;
use app_contacts_file::ContactsFile;
use app_voice_note::VoiceNotes;
use app_live::LiveChat;
use app_search::MessageSearch;
use app_shell::asks_for_password;
use hub_history::*;
use env_load::*;

/// Makepad's start. In a module of its own, because a computer asks something before it.
mod start {
    use super::App;
    use makepad_widgets::*;

    // Android/APK only ships fonts listed here (plus the International set).
    // WorldFonts `self:resources/fonts/…` members must match these logical paths
    // or glyphs render as boxes / missing icons.
    app_main!(
        App,
        font_assets: [
            "makepad_widgets/resources/fa-solid-900.ttf",
            "ghalbol_app/resources/fonts/NotoSans-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansDevanagari-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansBengali-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansTamil-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansTelugu-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansGujarati-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansKannada-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansMalayalam-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansGurmukhi-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansOriya-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansArabic-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansHebrew-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansThai-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansSinhala-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansMyanmar-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansKhmer-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansLao-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansTibetan-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansEthiopic-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansThaana-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansGeorgian-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansArmenian-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansMeeteiMayek-Regular.ttf",
            "ghalbol_app/resources/fonts/NotoSansOlChiki-Regular.ttf",
        ]
    );

    #[cfg(not(target_os = "android"))]
    pub(crate) const MAKEPAD: fn() = main;

    /// Makepad gives every file it reads from the Android package to this, because the fonts are
    /// packed there (`patches/makepad/packed_fonts.rs.patch`).
    #[cfg(target_os = "android")]
    #[unsafe(no_mangle)]
    fn app_unpack_asset(data: Vec<u8>) -> Option<Vec<u8>> {
        if ghalbol_font_pack::is_packed(&data) {
            ghalbol_font_pack::unpack(&data)
        } else {
            Some(data)
        }
    }
}

#[cfg(not(target_os = "android"))]
fn main() {
    // An update asks a new copy this before it lets it take the place of the old one.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("GhalBol {}", app_help::VERSION);
        return;
    }
    load_env_once();
    // The copy that runs already has come to the front and has the link.
    if host::is_first_copy(&host::default_app_namespace(), link_argument().as_deref()) {
        #[cfg(target_os = "ios")]
        host::when_woken(app_ask_password::open_account_when_woken);
        ghalbol_core::self_update::finish_at_start(app_help::VERSION);
        start::MAKEPAD();
    }
}


/// Room above the keyboard, in layout points, from which a chat keeps its call buttons.
const MIN_HEIGHT_FOR_CHAT_ACTIONS: f64 = 320.0;

/// Seconds after the start at which a Mac draws everything once more. Now and then the first page
/// came without its fields and buttons, and stayed so until something was drawn anew.
#[cfg(target_os = "macos")]
const DRAWN_AGAIN: [f64; 4] = [1.5, 4.0, 10.0, 25.0];

#[derive(Script, ScriptHook)]
pub struct App {
    #[live]
    ui: WidgetRef,
    #[rust]
    password: String,
    #[rust]
    composer: String,
    /// Frames still to draw after the app's start, see `on_event`.
    #[rust]
    first_frames: u8,
    /// Runs out when everything is drawn once more after the app's start, see `DRAWN_AGAIN`.
    #[cfg(target_os = "macos")]
    #[rust]
    drawn_again: Vec<Timer>,
    /// Text typed but not sent, for each chat that is not open.
    #[rust]
    drafts: HashMap<String, String>,
    /// The unsent text as it was saved last, and when.
    #[rust]
    drafts_saved: HashMap<String, String>,
    #[rust]
    drafts_saved_at: Option<std::time::Instant>,
    /// Shown above the transcript when the delivery mailbox is down after a send.
    #[rust]
    delivery_hint: String,
    /// What came of something the person did, shown over the end of the chat for a while.
    #[rust]
    chat_notice: String,
    #[rust]
    chat_notice_error: bool,
    #[rust]
    chat_notice_until: Option<std::time::Instant>,
    /// The notice as it is on screen.
    #[rust]
    painted_notice: String,
    #[rust]
    namespace: String,
    #[rust]
    session: Option<UnlockedSession>,
    #[rust]
    open_peer: String,
    /// The contact that the open "rename", "remove_contact" or "report" sheet is about.
    #[rust]
    sheet_peer: String,
    /// The name on the page "Share contact" when "Send to…" was tapped, and whose contact it is.
    #[rust]
    shared_name: Option<(String, String)>,
    /// What the person is about to write to us.
    #[rust]
    letter: Letter,
    /// Frames until the name field of the "rename" sheet is drawn and can take the cursor.
    #[rust]
    name_focus_in: u8,
    #[rust]
    seen_open_gen: f64,
    /// Unlock screen: open with the private key because the app password is forgotten.
    #[rust]
    use_key: bool,
    /// Unlock screen: a file with this private key and its algorithm was chosen.
    #[rust]
    key_file: Option<(String, String)>,
    /// "Start with a new account" was tapped, or a file chosen, while an account is on this device.
    #[rust]
    left_account: bool,
    /// The account being opened was not on this device, nor in its Google backup.
    #[rust]
    arrives: bool,
    /// The private key is to be saved as a file once the other copies are.
    #[rust]
    key_file_due: bool,
    /// The password was typed just before the choice of copies came, so it may save the key.
    #[rust]
    owner_here: bool,
    /// Unlock screen: "Forgot password?" was tapped, and what is possible is shown.
    #[rust]
    forgot: bool,
    /// Unlock screen: "Delete identity" was tapped. Asks first, and offers to show the private key.
    #[rust]
    confirm_delete: bool,
    /// Unlock screen: "Block a stolen account" was tapped once.
    #[rust]
    confirm_block: bool,
    /// The lines about a blocked account: the open one, and the one of the open chat.
    #[rust]
    account_block: (Option<String>, Option<String>),
    /// The private key is on the screen (delete question or Settings).
    #[rust]
    key_shown: bool,
    /// Its text, for "Copy" and "Save".
    #[rust]
    key_text: String,
    /// Sheet whose fields take app passwords; its fields are emptied when it closes.
    #[rust]
    password_page: String,
    #[rust]
    create_new: bool,
    /// "Advanced" was tapped for a new account: its algorithm can be chosen.
    #[rust]
    choose_algorithm: bool,
    #[rust]
    algorithm: String,
    #[rust]
    secret: String,
    #[rust]
    search: String,
    #[rust]
    message_search: MessageSearch,
    #[rust]
    paste: String,
    #[rust]
    add_pk: String,
    #[rust]
    add_alias: String,
    #[rust]
    page: String,
    #[rust]
    hub_tab: u8,
    /// Live window width. `0` means not measured yet — use the design desktop
    /// width so the side rail is not hidden before the first geom event.
    #[rust]
    window_w: f64,
    #[rust]
    shell_split: bool,
    /// Width of the side rail, as laid out.
    #[rust(176.0)]
    rail_w: f64,
    /// Width of the chat list beside an open room, as laid out.
    #[rust]
    list_w: f64,
    /// Width the person dragged the list to; `None` for the usual one.
    #[rust]
    chosen_list_w: Option<f64>,
    /// `list_w` when the running drag of `chat_divider` began.
    #[rust]
    divider_from: Option<f64>,
    #[rust]
    narrow_show_room: bool,
    #[rust]
    mic_muted: bool,
    #[rust]
    #[rust]
    call_open: bool,
    /// What goes on once Android's question about the microphone or camera is answered.
    #[rust]
    after_question: Option<AfterQuestion>,
    #[rust]
    call: CallScreen,
    /// Touch that may be dragging a horizontal button strip.
    #[rust]
    strip_touch: Option<crate::app_shell::StripTouch>,
    /// Finger on a page that may still become a scroll.
    #[rust]
    page_touch: Option<crate::page_drag::PageTouch>,
    /// Mirrors whether `call_view` is the active shell (for stale-call recovery).
    #[rust]
    call_view_visible: bool,
    /// The soft keyboard is on the screen: Back closes it first.
    #[rust]
    keyboard_up: bool,
    /// The app sent the keyboard away with the password page; it is still sliding down.
    #[rust]
    keyboard_leaving: bool,
    /// When a key of a hardware keyboard was pressed last.
    #[rust]
    key_pressed: Option<std::time::Instant>,
    /// It leaves too little room for every row of a chat.
    #[rust]
    cramped: bool,
    /// The open chat is with somebody not added yet.
    #[rust]
    stranger: bool,
    /// Points of the window above the keyboard.
    #[rust]
    keyboard_free: f64,
    /// 0 while it is down, or when it floats.
    #[rust]
    keyboard_height: f64,
    /// The height up to which the message box grows, in layout points. 0: as the screen sets it.
    #[rust]
    composer_max: f64,
    /// Draws left in which the field in use is brought into view, see `field_room.rs`.
    #[rust]
    field_draws: u8,
    #[rust]
    window_height: f64,
    /// Search and filters take turns on one line, and whether the search has it (`low_window.rs`).
    #[rust]
    search_folded: bool,
    #[rust]
    search_open: bool,
    /// Frames until the opened search field gets the cursor: it has to be drawn first.
    #[rust]
    search_focus_in: u8,
    /// Frames left in which the message box may still be drawn and then gets the cursor.
    #[rust]
    box_focus_in: u8,
    #[rust]
    ui_locked: bool,
    /// "Show only this chat": only the open chat can be read until the password is given.
    #[rust]
    only_chat: bool,
    /// A new account: the choice of copies must be answered once.
    #[rust]
    must_choose_copies: bool,
    /// Back on the screen: the phone may have stopped the app meanwhile.
    #[rust]
    look_at_background: bool,
    /// Above the chats (`show_off_time`).
    #[rust]
    shown_off_time: Option<host::OffTime>,
    /// When the app came back: a pause is noticed up to two seconds later.
    #[rust]
    look_at_background_at: Option<std::time::Instant>,
    /// A newer version of the app that can be had now.
    #[rust]
    newer: Option<ghalbol_core::update_check::Newer>,
    /// How far it is, as shown.
    #[rust]
    update_stage: Stage,
    /// The person tapped "Restart", which waits for the end of a call.
    #[rust]
    update_wanted: bool,
    /// The new version was started already, or could not be.
    #[rust]
    update_left: bool,
    /// Android's question about notices is open.
    #[rust]
    asking_notices: bool,
    /// Notices are answered: look whether something is missing to be reached.
    #[rust]
    look_at_permissions: bool,
    /// What the page "allow" is about.
    #[rust]
    allow: MissingPermissions,
    /// Account file chosen to open, before its password is given.
    #[rust]
    account_file: Option<Vec<u8>>,
    /// "Start with a new account" was tapped although the Google backup gave a copy back.
    #[rust]
    start_new: bool,
    /// The password that has just opened the app, until the fingerprint is offered in its place.
    #[rust]
    offer_password: String,
    /// The page that offers it was shown.
    #[rust]
    offer_shown: bool,
    /// The password screen has just appeared, or the app is back in front of it: ask the phone for
    /// the fingerprint, once.
    #[rust]
    ask_fingerprint: bool,
    /// The first screen, as last drawn, asks for a new password, not for the one of a copy.
    #[rust]
    asks_new_password: bool,
    /// This window asked where a file goes. After Android has made a new window it is false.
    #[cfg(phone)]
    #[rust]
    asked_where: bool,
    /// Unlock screen: an account was just deleted, and this is the one that was put aside for it.
    #[rust]
    old_is_back: bool,
    /// Unlock screen: "Other account on this device" was tapped.
    #[rust]
    other_account: bool,
    /// The typed password opens all of these, and one is to be chosen.
    #[rust]
    accounts: Vec<host::AccountHere>,
    #[rust]
    seen_account: f64,
    /// The chosen key file is of another account than the one on this device, which was left for it.
    #[rust]
    other_key: bool,
    /// Attachment that waits for the place chosen in Android's save dialog.
    #[cfg(phone)]
    #[rust]
    attachment_to_save: String,
    #[rust]
    window_limit: usize,
    #[rust]
    has_more: bool,
    /// Set while the chat shows a part of itself that ends before its newest message.
    #[rust]
    window_end: Option<host::WindowEnd>,
    #[rust]
    newest: Option<host::NewestLine>,
    #[rust]
    lang: String,
    #[rust]
    seen_play: f64,
    #[rust]
    seen_lang: f64,
    #[rust]
    seen_person: f64,
    #[rust]
    seen_ask: f64,
    #[rust]
    seen_sound: f64,
    /// The open page is one of `app_sounds`.
    #[rust]
    on_sounds: bool,
    /// Read when that page opens.
    #[rust]
    of_device: Vec<ghalbol_core::sounds::Sound>,
    /// A tap on "When to ask for the password" is being carried out.
    #[rust]
    ask_changing: bool,
    /// Since when the password page is hidden, because this device doesn't ask and the account is
    /// being opened.
    #[rust]
    password_page_hidden: Option<std::time::Instant>,
    /// The call that was on when the app left the screen.
    #[cfg(phone)]
    #[rust]
    call_when_left: Option<String>,
    /// The Contacts tab as drawn: its title, what it says without contacts, then name, key and mark of each.
    #[rust]
    contact_rows: Option<([String; 2], Vec<[String; 3]>)>,
    #[rust]
    seen_algo: f64,
    #[rust]
    pending_invite: String,
    #[rust]
    roster_ver: u64,
    #[rust]
    roster_query: String,
    #[rust]
    categories: Categories,
    #[rust]
    filter: ListFilter,
    /// The chosen filter as last brought into sight: it, the width of the strip, its own width.
    #[rust]
    filter_in_sight: (ListFilter, f64, f64),
    #[rust]
    seen_answered: f64,
    /// The chat that the core was told is being read, or nothing (`app_open_room.rs`).
    #[rust]
    read_peer: String,
    #[rust]
    hub_history: HubHistoryStack,
    #[rust]
    contacts_file: ContactsFile,
    #[rust]
    history_suppress: bool,
    /// Skip `apply_shell_layout` redraw when chrome flags/walks are unchanged.
    #[rust]
    shell_layout_sig: u64,
    /// `(public_key_hex, title)` of everybody with a chat, also those the list leaves out now.
    #[rust]
    roster_rows: Vec<(String, String)>,
    #[rust]
    lists: Lists,
    /// Set while `chat_log` goes to its end and its height still changes.
    #[rust]
    pin: Option<crate::chat_scroll::Settle>,
    /// A message kept where it is while the chat around it changes.
    #[rust]
    held: Option<(crate::chat_scroll::Place, crate::chat_scroll::Settle)>,
    /// Heights of the chat when it last stood at its end; `None` when it did not.
    #[rust]
    chat_end: Option<crate::chat_scroll::AtEnd>,
    /// Where the chat stood when a photo or the page before sending covered it; `None` at its end.
    #[rust]
    photo_place: Option<crate::chat_scroll::Place>,
    /// A finger is on the screen.
    #[rust]
    chat_touched: bool,
    /// Line count of the last rendered transcript — growth + near-bottom ⇒ pin.
    #[rust]
    chat_lines_len: usize,
    /// Messages that arrived below what is on screen, while scrolled up.
    #[rust]
    unseen: usize,
    /// `unseen` as `newest_button` shows it; `None` while the button is hidden.
    #[rust]
    newest_button: Option<usize>,
    /// Peer whose transcript `chat_log` currently shows; a change forces a pin.
    #[rust]
    chat_lines_peer: String,
    /// `host::transcript_revision` at the last transcript load.
    #[rust]
    chat_rev: u64,
    /// Day the open room was painted; "Today" is wrong after midnight.
    #[rust]
    painted_day: i32,
    /// Photo open full screen, by its path; empty when none is.
    #[rust]
    open_photo: String,
    /// Picked photos and files that wait for a caption and Send (`app_send_files.rs`).
    #[rust]
    files_to_send: Option<crate::app_send_files::FilesToSend>,
    /// The page that takes a photo (`app_camera.rs`).
    #[rust]
    camera_page: Option<crate::app_camera::CameraPage>,
    /// What is passed on, while the person chooses who gets it (`app_forward.rs`).
    #[rust]
    forward: Option<crate::app_forward::Forward>,
    #[rust]
    seen_send_file: f64,
    /// Painted messages, same order as `chat_log`; what a hold or a swipe acts on.
    #[rust]
    chat_rows: Vec<crate::app_message::Row>,
    /// Id of the message whose options are open; empty when none are.
    #[rust]
    message_menu: String,
    /// The link its options are for; empty while they are for the message.
    #[rust]
    tapped_link: String,
    #[rust]
    seen_option: f64,
    /// Message that the next text answers.
    #[rust]
    reply_to: Option<host::Quote>,
    /// Own message whose new version is being written.
    #[rust]
    editing: Option<crate::app_message::Editing>,
    /// Edited message that shows its earlier versions.
    #[rust]
    history_of: String,
    /// The question for old messages that the open sheet answers.
    #[rust]
    question: String,
    #[rust]
    pinned: Option<host::Quote>,
    #[rust]
    swipe: Option<crate::app_message::Swipe>,
    /// Message to bring into sight once the chat is laid out.
    #[rust]
    reveal: Option<crate::app_message::Reveal>,
    /// Room ⋮ menu is open.
    #[rust]
    chat_menu_open: bool,
    /// Voice notes being recorded or waiting to be sent.
    #[rust]
    voice: VoiceNotes,
    /// Live with the person of the open chat (`app_live.rs`).
    #[rust]
    live_chat: LiveChat,
    /// Last status strip painted above the transcript (skip `chat_log.render` on poll).
    /// Nothing means not known: an old line may still stand there and has to be painted over.
    #[rust]
    painted_call_strip: Option<String>,
}

impl AppMain for App {
    fn script_mod(vm: &mut ScriptVm) -> ScriptValue {
        crate::makepad_widgets::script_mod(vm);
        // Before everything that has a colour.
        look::script_mod(vm);
        crate::chat_photo::script_mod(vm);
        // Before the faces: they give these widgets the app's fonts too.
        crate::call_stage::script_mod(vm);
        crate::call_button::script_mod(vm);
        crate::menu_row::script_mod(vm);
        crate::nav_bar::script_mod(vm);
        crate::link_text::script_mod(vm);
        crate::pane_divider::script_mod(vm);
        crate::voice_bar::script_mod(vm);
        crate::emoji_grid::script_mod(vm);
        crate::bubble_foot::script_mod(vm);
        crate::splash_faces::script_mod(vm);
        // Before the first namespace read: `GHALBOL_APP_ID` picks the data directory.
        load_env_once();
        if !vm.is_reload() {
            let ns = host::default_app_namespace();
            let exists = host::keystore_exists(&ns);
            let primary = if exists {
                "Unlock"
            } else {
                "Start with a new account"
            };
            let hint = if exists {
                "Enter your password to unlock this device."
            } else {
                "Choose a password."
            };
            script_eval!(vm, {
                mod.state = {
                    screen: "identity"
                    status: ""
                    problem: ""
                    hint: #(hint)
                    primary: #(primary)
                    self_line: ""
                    roster: []
                    roster_empty_title: "No chats yet"
                    roster_empty_body: "Scan a QR or paste an invitation to start a chat."
                    roster_empty_gen: 0
                    transcript: ""
                    lines: []
                    selected_pk: ""
                    selected_mid: ""
                    call_line: ""
                    open_gen: 0
                    play_gen: 0
                    play_path: ""
                    play_action: ""
                    lang_gen: 0
                    message_faces: []
                    message_options: []
                    option: ""
                    option_gen: 0
                    algo: "secp256k1"
                    algo_line: "Algorithm: secp256k1"
                    algo_gen: 0
                    languages: []
                    lang_code: ""
                    // The page over the chat list.
                    sheet_title: ""
                    sheet_body: ""
                    // Several accounts with the typed password.
                    accounts: []
                    account: ""
                    account_gen: 0
                    asks: []
                    ask: ""
                    ask_gen: 0
                    sounds: []
                    sound: ""
                    sound_listen: ""
                    sound_gen: 0
                    people: []
                    people_action: ""
                    // The Contacts tab, and what it says while there are none.
                    contacts: []
                    contacts_none: ""
                    // Page before sending: one entry for each picked file, and the tapped one.
                    send_files: []
                    send_file: ""
                    send_file_gen: 0
                    person: ""
                    person_gen: 0
                    // "No reply needed" of the chat list.
                    answered: ""
                    answered_gen: 0
                    your_turn: "0"
                    // The person's own categories above the chats and above the contacts, and the tapped one.
                    chat_categories: []
                    contact_categories: []
                    category: ""
                    category_gen: 0
                    t_no_reply: ""
                    // "Show only this chat".
                    read_only: ""
                    // Words inside list templates; apply_language translates them.
                    t_download: "Download"
                    t_open: "Open"
                    t_save: "Save"
                }
                true
            });
        }
        crate::splash_ui::script_mod(vm)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event) {
        self.watch_live_finger(event);
        // The call page and the pages of photos are dark, the app is light.
        cx.set_system_bar_appearance(if self.call_covers_app() || self.chat_is_covered() {
            SystemBarAppearance::LightIcons
        } else {
            SystemBarAppearance::Auto
        });
        self.on_event(cx, event);
        self.hold_lock(cx);
        self.sync_open_room(cx);
        host::set_app_locked(asks_for_password(self.session.is_some(), self.ui_locked));
        self.keep_talking(cx);
    }
}

/// The invitation link the app was started with.
fn link_argument() -> Option<String> {
    let link = std::env::args().skip(1).find(|arg| {
        let t = arg.trim();
        t.starts_with("ghalbol://") || t.contains("ghalbol.com/connect/")
    })?;
    Some(strip_surrounding_quotes(&link))
}

/// For the test in the simulator: what happens to the keyboard and the focus. Never what is typed.
#[cfg(all(target_os = "ios", debug_assertions))]
fn tell_of_typing(cx: &Cx, event: &Event) {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static FRAMES: AtomicU32 = AtomicU32::new(0);
    static DRAWS: AtomicU32 = AtomicU32::new(0);
    let what = match event {
        Event::NextFrame(_) => {
            FRAMES.fetch_add(1, Relaxed);
            return;
        }
        Event::Draw(_) => {
            DRAWS.fetch_add(1, Relaxed);
            return;
        }
        Event::VirtualKeyboard(change) => format!("{change:?}"),
        Event::PhysicalKeyboard(change) => format!("{change:?}"),
        Event::KeyFocus(change) => format!("focus {:?} to {:?}", change.prev, change.focus),
        Event::TextInput(_) => "letters".to_string(),
        Event::KeyDown(_) => "key".to_string(),
        Event::TouchUpdate(touch) => {
            let states: Vec<_> = touch.touches.iter().map(|one| (one.state, one.abs)).collect();
            format!("touch at {:.3}: {states:?}", touch.time)
        }
        _ => return,
    };
    eprintln!(
        "typing: after {} frames and {} pictures: {what}, other keyboard {}, a field has the focus {}",
        FRAMES.swap(0, Relaxed),
        DRAWS.swap(0, Relaxed),
        cx.keyboard.has_physical_keyboard(),
        !cx.has_key_focus(Area::Empty),
    );
}

impl App {
    fn on_event(&mut self, cx: &mut Cx, event: &Event) {
        #[cfg(all(target_os = "ios", debug_assertions))]
        tell_of_typing(cx, event);
        if self.keyboard_already_left(cx, event) {
            return;
        }
        if matches!(event, Event::LiveEdit | Event::ScriptReapply) {
            self.mask_fields_again(cx);
            self.show_switches_again(cx);
            self.show_invite_buttons(cx);
            self.paint_nav_tabs(cx);
            self.show_hints_again(cx);
            // The widths of the columns are set anew with the screens too.
            self.shell_layout_sig = u64::MAX;
            self.composer_max = 0.0;
            self.keep_edge_free(cx);
            self.apply_shell_layout(cx);
            if self.only_chat {
                self.sync_only_chat(cx);
            }
            self.show_voice_bar_again(cx);
            self.show_account_block_lines(cx);
            self.show_chat_title(cx);
            self.stop_live_talk(cx);
            self.show_live_bar(cx);
            self.painted_notice.clear();
            // Which filter and which algorithm is chosen shows in colours given from here.
            if !self.namespace.is_empty() {
                self.push_identity_copy(cx);
            }
            self.show_sheet_button(cx, self.keyboard_free);
            self.contact_rows = None;
            self.forget_category_chips(cx);
            self.roster_ver = u64::MAX;
            self.refresh_roster(cx);
        }
        if let Event::KeyFocus(focus) = event {
            self.search_lost_cursor(cx, focus.prev);
        }
        self.watch_voice_slide(cx, event);
        if self.namespace.is_empty() {
            self.namespace = host::default_app_namespace();
            self.begin_new_account();
            #[cfg(not(target_os = "android"))]
            ghalbol_core::problem_note::install(&self.namespace, app_help::VERSION);
            self.roster_ver = u64::MAX;
            #[cfg(target_os = "android")]
            if look::install_android_context() {
                // The data directory is known only now.
                ghalbol_core::problem_note::install(&self.namespace, app_help::VERSION);
            }
            host::use_put_aside_at_start(&self.namespace);
            // After the Android context: the choice is read from the data directory,
            // and the language also writes the restart notice's words for the Java receiver.
            self.lang = host::ui_locale(&self.namespace).unwrap_or_else(i18n::system_code);
            i18n::set_lang(&self.lang);
            host::note_why_in_front();
            if self.pending_invite.is_empty() {
                if let Some(url) = host::take_view_invite() {
                    self.pending_invite = url;
                }
            }
            host::ask_install_invite(&self.namespace);
            // Before unlock: a copy opened in another app may be left from the last run.
            host::remove_opened_copies();
            // Started at login, the window can stay behind others: the first focus says it is not.
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
            host::set_window_focused(false);
            host::desktop_session_start(&self.namespace);
            if let Some(link) = link_argument() {
                self.pending_invite = link;
            }
            start_ui_poll();
            host::on_call_picture(signal_picture);
            host::on_live_change(signal_live);
            self.join_running_session();
            // Its `Resume` came before this window listened, and the last one left as hidden. First
            // whether it is open: only then does the camera of a call come back with it.
            #[cfg(phone)]
            {
                host::set_app_locked(asks_for_password(self.session.is_some(), self.ui_locked));
                host::set_app_visible(true);
            }
            self.push_identity_copy(cx);
            self.apply_language(cx);
            self.show_joined_session(cx);
            self.open_without_password(cx);
            self.refresh_call_line(cx);
        }
        match event {
            Event::Shutdown | Event::QuitRequested(_) => {
                self.save_drafts(cx);
                if !matches!(event, Event::Shutdown) || host::window_ends_call() {
                    let _ = host::end_call();
                }
                self.call_open = false;
                if matches!(event, Event::Shutdown) {
                    host::leave_to_next_copy();
                    #[cfg(phone)]
                    if !host::window_ends_call() {
                        self.leave_page_to_next_window();
                    }
                    // The app can go on without a window.
                    self.session = None;
                    host::close_notices();
                }
            }
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
            Event::WindowGotFocus(_) => {
                host::set_window_focused(true);
                self.look_for_update();
            }
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
            Event::WindowLostFocus(_) => host::set_window_focused(false),
            // What the first two frames show can be the bare background: a new device draws a third
            // one by itself when Android reports the screen's edges, Android 8 has no such report.
            Event::Startup => {
                self.first_frames = 4;
                crate::bg_jobs::follow_update();
                let _ = cx.new_next_frame();
                #[cfg(target_os = "macos")]
                {
                    self.drawn_again = DRAWN_AGAIN.map(|after| cx.start_timeout(after)).to_vec();
                }
                // A fresh start brings no `Resume`.
                #[cfg(phone)]
                self.look_at_background_again(cx);
                self.ask_fingerprint = true;
            }
            #[cfg(target_os = "macos")]
            Event::Timer(timer) if self.drawn_again.iter().any(|again| again.is_timer(timer).is_some()) => {
                cx.redraw_all();
            }
            Event::WindowGeomChange(change) => {
                self.window_height = change.new_geom.inner_size.y;
                self.apply_shell_widths(cx, change.new_geom.inner_size.x);
            }
            // After IME reflow shrinks chat_log, pin to the latest messages so
            // they stay above the keyboard — never left scrolled under it.
            Event::VirtualKeyboard(VirtualKeyboardEvent::DidShow { height, .. })
            | Event::VirtualKeyboard(VirtualKeyboardEvent::WillShow { height, .. }) => {
                self.keyboard_up = true;
                // In landscape the bars would push the message box under the keyboard.
                self.keyboard_height = *height;
                self.keep_edge_free(cx);
                self.keyboard_free = self.window_height - height;
                self.cramped = self.keyboard_free < MIN_HEIGHT_FOR_CHAT_ACTIONS;
                self.show_chat_rows(cx);
                self.make_room_for_field(cx, self.keyboard_free);
                if !self.open_peer.is_empty() {
                    self.pin_chat_bottom(cx);
                }
            }
            // The soft keyboard went down while the composer still holds key
            // focus: that is the user dismissing it (back / IME down arrow).
            // A focused TextInput re-requests the IME on its next draw, so
            // release focus — the keyboard comes back only when the user taps
            // a field again. Not while somebody types on a hardware keyboard: there
            // Android hides the soft one on its own.
            Event::VirtualKeyboard(VirtualKeyboardEvent::DidHide { .. }) => {
                self.keyboard_up = false;
                self.keyboard_height = 0.0;
                self.keep_edge_free(cx);
                self.cramped = false;
                self.show_chat_rows(cx);
                self.make_room_for_field(cx, self.window_height);
                let typing = self.key_pressed.is_some_and(|at| at.elapsed().as_secs() < 1);
                // On iPhone the field stays the one that gets the letters: iOS also hides the
                // soft keyboard when another one is connected, and Makepad doesn't bring it back
                // before the next tap.
                let stays = cfg!(target_os = "ios") || (typing && cx.keyboard.has_physical_keyboard());
                if !stays {
                    self.release_composer_key_focus(cx);
                    self.release_caption(cx);
                    self.release_field(cx);
                }
            }
            // The next field, with the keyboard still up.
            Event::KeyFocus(_) if self.keyboard_up => {
                self.make_room_for_field(cx, self.keyboard_free);
            }
            Event::NextFrame(_) => {
                self.settle_chat(cx);
                self.apply_reveal(cx);
                self.focus_name_field(cx);
                self.focus_opened_search(cx);
                self.focus_drawn_message_box(cx);
                self.slide_call_bars(cx, event);
                self.follow_camera(cx);
                self.fit_invite_picture(cx);
                if self.first_frames > 0 {
                    self.first_frames -= 1;
                    cx.redraw_all();
                    let _ = cx.new_next_frame();
                }
            }
            Event::MouseDown(mouse) if mouse.button.is_back() => {
                if self.navigate_back(cx, true) {
                    return;
                }
            }
            Event::MouseDown(mouse) if mouse.button.is_forward() => {
                if self.navigate_forward(cx) {
                    return;
                }
            }
            Event::KeyDown(key)
                if key.key_code == KeyCode::Escape
                    || (key.key_code == KeyCode::Back && !cfg!(phone))
                    || (key.key_code == KeyCode::ArrowLeft && key.modifiers.alt) =>
            {
                // Android KEYCODE_BACK is Event::BackPressed only — KeyCode::Back
                // here would double-pop. Desktop XF86Back / Escape / Alt+← share navigate_back.
                if self.navigate_back(cx, true) {
                    return;
                }
            }
            Event::KeyDown(key)
                if key.key_code == KeyCode::ArrowRight && key.modifiers.alt =>
            {
                if self.navigate_forward(cx) {
                    return;
                }
            }
            _ => {}
        }
        if matches!(event, Event::Background | Event::Pause) {
            self.save_drafts(cx);
            self.hide_shown_key(cx);
        }
        // Not on a pause: Android's question about the microphone is one.
        if matches!(event, Event::Background) {
            self.close_camera_page(cx);
            self.end_live();
            ghalbol_core::sounds::stop();
            if !asks_for_password(self.session.is_some(), self.ui_locked) {
                host::note_used(&self.namespace);
            }
        }
        if self.divider_pointer(cx, event) {
            return;
        }
        let panned = self.strip_pan(cx, event);
        let event = panned.as_ref().unwrap_or(event);
        let held = self.page_drag(cx, event);
        let event = held.as_ref().unwrap_or(event);
        // Edge swipe: left → back, right → forward (Android + desktop). Before `send_release`, which
        // moves the end of a tap on the send button: that would read as a swipe from the right edge.
        if self.edge_swipe_pointer(cx, event) {
            return;
        }
        let released = self.send_release(cx, event);
        let event = released.as_ref().unwrap_or(event);
        if self.message_pointer(cx, event) {
            return;
        }
        #[cfg(phone)]
        match event {
            Event::Background => {
                host::set_app_visible(false);
                self.ask_fingerprint = false;
                self.note_away();
            }
            Event::Foreground | Event::Resume => {
                // First, so that no chat counts as read.
                self.lock_after_long_away(cx);
                host::note_why_in_front();
                // Android tells of a tapped notice between the two. The chat that was open before
                // must not count as read when the tap is for another one.
                if matches!(event, Event::Resume) {
                    if self.session.is_some() && !self.ui_locked {
                        self.open_tapped_chat(cx);
                    }
                    self.sync_open_room(cx);
                    host::set_app_visible(true);
                    // A photo or file that came while the system's file picker was in front was
                    // counted as unread. The open chat is being read again.
                    self.read_open_chat_again(cx);
                }
                self.look_at_microphone(cx);
                self.look_at_copies_again(cx);
                self.look_at_background_again(cx);
                self.look_at_permissions_again(cx);
                self.look_for_update();
                self.open_new_link(cx);
                // Not on `Resume` alone: the phone's own question may have been the pause before it.
                self.ask_fingerprint |= matches!(event, Event::Foreground);
                self.follow_device_language(cx);
                if self.session.is_none() || self.ui_locked {
                    // The person may have removed their fingers from the phone meanwhile.
                    self.push_identity_copy(cx);
                }
            }
            _ => {}
        }
        if let Event::PermissionResult(_) = event {
            self.question_answered(cx);
        }
        if let Event::KeyDown(_) = event {
            self.key_pressed = Some(std::time::Instant::now());
        }
        if let Event::Draw(_) = event {
            self.close_up_list(cx);
        }
        self.match_event(cx, event);
        self.ui.handle_event(cx, event, &mut Scope::empty());
        // A flick can pass a hundred rows between two polls.
        if matches!(event, Event::NextFrame(_)) && self.session.is_some() && !self.ui_locked {
            self.draw_more_rows(cx);
        }
        if let Event::Draw(_) = event {
            self.stay_at_end(cx);
            self.keep_field_in_view(cx);
            self.look_at_invite_picture(cx);
            self.fit_composer(cx);
            self.show_last_words(cx);
            self.sync_camera_button(cx);
            self.sync_copies_action(cx);
        }
        // `roster_list.on_item_tap` bumps `open_gen` during the FingerUp above;
        // that path does not always emit a WidgetAction, so open the room here
        // rather than waiting for a later Event::Actions. Buttons in a chat that call the
        // script (`on_click`) are the same.
        self.sync_open_chat(cx);
        self.sync_message_option(cx);
        self.sync_person(cx);
        self.sync_file_to_send(cx);
        self.sync_no_reply(cx);
        self.sync_category_chip(cx);
        self.sync_play(cx);
        self.sync_language(cx);
        self.sync_ask_password(cx);
        self.sync_sounds(cx);
        self.hush_left_page();
        self.open_tapped_account(cx);
        if let Event::Signal = event {
            // Pictures come up to 60 times a second: draw them without the full poll.
            let due = take_signal();
            if due.live {
                self.sync_live(cx);
            }
            if due.picture {
                self.refresh_pictures(cx);
            }
            if due.poll {
                look::follow_device(cx);
                self.show_decoded_photos(cx);
                self.drain_events(cx);
                // Poll may join via QR / roster bumps — open the room same frame.
                self.sync_open_chat(cx);
                clear_script_leftovers(cx);
            }
        }
    }
}

/// Each `script_eval!` leaves objects behind. Makepad clears them only after it has drawn, and out of
/// sight nothing is drawn: there they piled up by about 10 MB an hour.
fn clear_script_leftovers(cx: &mut Cx) {
    cx.with_vm(|vm| {
        if vm.heap().needs_gc() {
            vm.gc();
        }
    });
}

/// Avatar glyph for a roster row: first letter of the display name, upper-cased;
/// `#` when the title is only a key fragment / punctuation (Flutter `_avatarInitial`).
impl App {
    fn paint_nav_tabs(&mut self, cx: &mut Cx) {
        let tab = self.hub_tab;
        let pairs: [(&[LiveId], &[LiveId], bool); 4] = [
            (ids!(tab_chats), ids!(tab_chats_on), tab == 0),
            (ids!(tab_contacts), ids!(tab_contacts_on), tab == 1),
            (ids!(tab_invite), ids!(tab_invite_on), tab == 2),
            (ids!(tab_settings), ids!(tab_settings_on), tab == 3),
        ];
        for (idle, on, selected) in pairs {
            // Clear stuck hover/focus so a deselected face never stays lit.
            self.ui.button(cx, idle).reset_hover(cx);
            self.ui.button(cx, on).reset_hover(cx);
            self.ui.widget(cx, idle).set_visible(cx, !selected);
            self.ui.widget(cx, on).set_visible(cx, selected);
        }
        self.ui.nav_bar(cx, ids!(bottom_nav_bar)).select(cx, tab as usize);
        let marks = [ids!(mark_chats), ids!(mark_contacts), ids!(mark_invite), ids!(mark_settings)];
        for (peer, path) in marks.into_iter().enumerate() {
            let ink = if peer == tab as usize { vec4(1.0, 1.0, 1.0, 1.0) } else { look::color("soft") };
            let mut mark = self.ui.widget(cx, path);
            script_apply_eval!(cx, mark, { draw_text +: { color: #(ink) } });
        }
    }
}

#[cfg(test)]
mod screen_words {
    use super::*;

    #[test]
    fn polls_that_draw_nothing_leave_nothing_behind() {
        let (mut cx, mut app) = screens();
        let mut poll = |times: usize| {
            for _ in 0..times {
                crate::env_load::request_poll();
                app.on_event(&mut cx, &Event::Signal);
            }
            cx.with_vm(|vm| vm.heap().gc_live_len())
        };
        let soon = poll(2_000);
        let later = poll(20_000);
        assert!(later < soon * 3, "{soon} script values after 2000 polls, {later} after 22000");
    }

    /// The screens as they are drawn from the code, without a window.
    fn screens() -> (Cx, App) {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        let app = cx.with_vm(|vm| {
            let value = App::script_mod(vm);
            App::script_from_value(vm, value)
        });
        (cx, app)
    }

    /// Between light and dark, and when the device is turned or its display size changes. Before this
    /// was repaired the app stopped here in Urdu, Tamil, Bengali, Russian and others.
    #[test]
    fn the_screens_are_read_again_in_every_language() {
        let (mut cx, mut app) = screens();
        for code in ghalbol_core::i18n::pack_codes() {
            app.lang = code.into();
            app.apply_language(&mut cx);
            for how in [Apply::ScriptReapply, Apply::Rebake] {
                cx.with_vm(|vm| {
                    let value = vm.with_reload(App::script_mod);
                    app.script_apply(vm, &how, &mut Scope::empty(), value);
                });
            }
        }
    }

    /// The screens are read again before some pages were ever open: a word they look for must be there.
    #[test]
    fn every_word_the_screens_read_is_there_from_the_start() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut names = std::collections::BTreeSet::new();
        for path in std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().path()) {
            let is_screen = path.file_name().unwrap().to_string_lossy().starts_with("splash_");
            let code = std::fs::read_to_string(&path).unwrap();
            for (at, found) in code.match_indices(if is_screen { "state." } else { "mod.state." }) {
                let rest = &code[at + found.len()..];
                let end = rest.find(|c: char| !c.is_ascii_lowercase() && c != '_').unwrap_or(rest.len());
                names.insert(rest[..end].to_string());
            }
        }
        names.remove("");
        assert!(names.contains("sheet_title") && names.contains("t_no_reply") && names.len() > 40, "{names:?}");

        let (mut cx, _app) = screens();
        cx.with_vm(|vm| {
            let state = script_eval!(vm, { mod.state }).as_object().unwrap();
            let missing: Vec<_> = names
                .into_iter()
                .filter(|name| {
                    let word = vm.bx.heap.value(state, LiveId::from_str(name).into(), NoTrap);
                    word.is_nil() || word.is_err()
                })
                .collect();
            assert!(missing.is_empty(), "not in mod.state at the start: {missing:?}");
        });
    }
}
