//! Which chat is being read. Messages that arrive in it count as read, also for the sender, and post
//! no notice, so it is only a chat that the person really has in front of them.

use ghalbol_core::host;
use makepad_widgets::*;

use crate::App;

/// Less than this under the open ⋮ menu has no room for a message of one line.
const ONE_MESSAGE: f64 = 64.0;

/// What the window shows, as far as it can hide the messages of the open chat.
#[derive(Clone, Copy)]
struct InFront {
    /// The account is open and unlocked.
    unlocked: bool,
    /// Chats, not Contacts, Invite or Settings.
    chats: bool,
    /// Beside the list, or in its place on a narrow window.
    room: bool,
    /// Settings pages, languages, scanning, an invitation …
    page: bool,
    /// A photo, the camera or the files before sending.
    photo: bool,
    /// The ⋮ menu, in a window so low that it leaves no room for the newest message.
    menu: bool,
    /// The call on the whole window. A small one leaves the chat in sight.
    call: bool,
}

impl InFront {
    fn shows_messages(self) -> bool {
        self.unlocked
            && self.chats
            && self.room
            && !(self.page || self.photo || self.menu || self.call)
    }
}

impl App {
    fn in_front(&self, cx: &mut Cx) -> InFront {
        InFront {
            unlocked: self.session.is_some() && !self.ui_locked,
            chats: self.hub_tab == 0,
            room: self.shell_split || self.narrow_show_room || self.only_chat,
            page: !self.page.is_empty(),
            photo: self.chat_is_covered(),
            menu: self.chat_menu_open
                && self.ui.widget(cx, ids!(chat_log)).area().rect(cx).size.y < ONE_MESSAGE,
            call: self.call_covers_app(),
        }
    }

    /// Tell the core which chat is being read. Runs after every event, so a new page that hides the
    /// chat needs nothing of its own as long as [`InFront`] knows it. Nothing else opens a room.
    pub(crate) fn sync_open_room(&mut self, cx: &mut Cx) {
        let shows = !self.open_peer.is_empty() && self.in_front(cx).shows_messages();
        let peer = if shows { self.open_peer.as_str() } else { "" };
        if peer == self.read_peer {
            return;
        }
        self.read_peer = peer.to_string();
        if self.read_peer.is_empty() {
            host::set_open_room(None);
        } else {
            host::set_open_room(Some(&self.read_peer));
            host::clear_unread(&self.namespace, &self.read_peer);
        }
    }

    /// Something may have come for the open chat while the app was not in front.
    pub(crate) fn read_open_chat_again(&mut self, cx: &mut Cx) {
        self.read_peer.clear();
        self.sync_open_room(cx);
    }

    /// Whatever the core still holds as open from a window before this one.
    pub(crate) fn close_room_of_window_before(&mut self) {
        self.read_peer.clear();
        host::set_open_room(None);
    }
}

#[cfg(test)]
mod tests {
    use super::InFront;

    const CHAT: InFront = InFront {
        unlocked: true,
        chats: true,
        room: true,
        page: false,
        photo: false,
        menu: false,
        call: false,
    };

    #[test]
    fn a_chat_is_read_only_while_its_messages_are_in_sight() {
        assert!(CHAT.shows_messages());
        for (what, front) in [
            ("locked", InFront { unlocked: false, ..CHAT }),
            ("Settings beside the rail", InFront { chats: false, ..CHAT }),
            ("the list on a phone", InFront { room: false, ..CHAT }),
            ("a page", InFront { page: true, ..CHAT }),
            ("a photo", InFront { photo: true, ..CHAT }),
            ("the menu", InFront { menu: true, ..CHAT }),
            ("a call on the whole window", InFront { call: true, ..CHAT }),
        ] {
            assert!(!front.shows_messages(), "{what}");
        }
    }

    /// A second place that opens a room would not know what lies in front of it.
    #[test]
    fn only_this_file_opens_a_room() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        for file in std::fs::read_dir(dir).unwrap() {
            let path = file.unwrap().path();
            if !path.is_file() || path.ends_with("app_open_room.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(!text.contains("host::set_open_room"), "{}", path.display());
        }
    }
}
