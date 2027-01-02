//! Pass something on, a message or what another app shared: the page where the person chooses who gets it.

use ghalbol_core::host::{self, RosterEntry, Shared};
use makepad_widgets::*;

use crate::App;
use crate::chat_helpers::*;
use crate::{i18n, menu_row};

pub(crate) const PAGE: &str = "send_to";

enum What {
    /// The message `id` of the chat with `from`.
    Message { from: String, id: String },
    Shared(Shared),
}

/// What is passed on, and who was chosen so far.
pub(crate) struct Forward {
    what: What,
    chosen: Vec<String>,
    search: String,
    /// Whose contact it is: that person needs none of themselves.
    about: String,
}

impl Forward {
    fn new(what: What) -> Self {
        Self { what, chosen: Vec::new(), search: String::new(), about: String::new() }
    }

    /// The beginning of a shared text, so that the person sees what goes out.
    fn shown(&self) -> String {
        const LETTERS: usize = 160;
        let What::Shared(Shared { text, .. }) = &self.what else {
            return String::new();
        };
        match text.char_indices().nth(LETTERS) {
            Some((end, _)) => format!("{}…", text[..end].trim_end()),
            None => text.clone(),
        }
    }

    pub(crate) fn has_people(&self) -> bool {
        !self.chosen.is_empty()
    }

    /// Choose, or take back.
    fn toggle(&mut self, peer: &str) {
        let before = self.chosen.len();
        self.chosen.retain(|p| !peer_public_key_eq(p, peer));
        if self.chosen.len() == before {
            self.chosen.push(peer.to_string());
        }
    }

    /// Who is on the page: contacts that fit the search, as in the chat list. Whoever is chosen
    /// stays in sight.
    fn people(&self, roster: Vec<RosterEntry>) -> Vec<(RosterEntry, bool)> {
        let search = self.search.trim().to_lowercase();
        roster
            .into_iter()
            .filter(|r| r.is_known && !r.is_blocked && !r.account_blocked && !peer_public_key_eq(&r.public_key_hex, &self.about))
            .map(|r| {
                let on = self.chosen.iter().any(|p| peer_public_key_eq(p, &r.public_key_hex));
                (r, on)
            })
            .filter(|(r, on)| *on || r.title.to_lowercase().contains(&search))
            .collect()
    }
}

impl App {
    /// Ask who gets the message `id` of the open chat.
    pub(crate) fn ask_who_gets(&mut self, cx: &mut Cx, id: &str) {
        let what = What::Message { from: self.open_peer.clone(), id: id.to_string() };
        self.show_who_gets(cx, what, "forward", "send");
    }

    /// Ask who gets the contact `about`, in the words that are sent.
    pub(crate) fn ask_who_gets_contact(&mut self, cx: &mut Cx, about: String, text: String) {
        self.show_who_gets(cx, What::Shared(Shared { text, files: Vec::new() }), "send_to", "send");
        if let Some(forward) = &mut self.forward {
            forward.about = about;
        }
        self.paint_who_gets(cx);
    }

    /// Ask who gets what another app shared, if it did.
    pub(crate) fn ask_for_shared(&mut self, cx: &mut Cx) {
        if self.only_chat || self.must_choose_copies {
            return;
        }
        if let Some(shared) = host::take_shared() {
            self.drop_files_to_send(cx);
            if !self.page.is_empty() {
                self.close_sheet(cx);
            }
            let go = if shared.files.is_empty() { "send" } else { "go_on" };
            self.show_who_gets(cx, What::Shared(shared), "send_to", go);
        }
    }

    fn show_who_gets(&mut self, cx: &mut Cx, what: What, title: &str, go: &str) {
        self.release_composer_key_focus(cx);
        self.forward = Some(Forward::new(what));
        self.ui.text_input(cx, ids!(people_search)).set_text(cx, "");
        let title = i18n::tr(title);
        self.ui.label(cx, ids!(people_title)).set_text(cx, &title);
        self.show_sheet(cx, PAGE, &title, String::new(), &i18n::tr(go));
        self.paint_who_gets(cx);
    }

    pub(crate) fn paint_who_gets(&mut self, cx: &mut Cx) {
        let Some(forward) = &self.forward else {
            return;
        };
        let people = forward.people(host::list_roster(&self.namespace).unwrap_or_default());
        let body = match (people.is_empty(), forward.search.is_empty()) {
            (false, _) => forward.shown(),
            (true, true) => i18n::tr("none"),
            (true, false) => i18n::tr("no_matches"),
        };
        script_eval!(cx, {
            mod.state.people_action = "choose"
            mod.state.people = []
            mod.state.sheet_body = #(body)
            true
        });
        let drawn = self.lists.people.of(people.len());
        for (n, (person, on)) in people.into_iter().enumerate() {
            if n >= drawn && !on {
                continue;
            }
            let sign = if on { menu_row::CHOSEN } else { menu_row::NOT_CHOSEN };
            let (name, pk) = (person.title, person.public_key_hex);
            script_eval!(cx, {
                mod.state.people.push({ sign: #(sign) name: #(name) pk: #(pk) on: #(on) })
                true
            });
        }
        script_eval!(cx, { ui.sheet_copy.render() });
        self.show_sheet_button(cx, self.keyboard_free);
        self.ui.widget(cx, ids!(sheet_view)).redraw(cx);
    }

    pub(crate) fn on_forward_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.page != PAGE {
            return;
        }
        if let Some(text) = self.ui.text_input(cx, ids!(people_search)).changed(actions)
            && let Some(forward) = &mut self.forward
        {
            forward.search = text;
            self.lists.people = Default::default();
            self.paint_who_gets(cx);
        }
    }

    /// Somebody on the page was tapped.
    pub(crate) fn toggle_who_gets(&mut self, cx: &mut Cx, peer: &str) {
        if let Some(forward) = &mut self.forward {
            forward.toggle(peer);
            self.paint_who_gets(cx);
        }
    }

    /// Send, or look at the shared files first. Goes to the chat of the one person who gets it, or back.
    pub(crate) fn forward_now(&mut self, cx: &mut Cx) {
        let Some(Forward { what, chosen, .. }) = self.forward.take_if(|f| f.has_people()) else {
            return;
        };
        // A contact that went out is done with, and Back leads to the chat before it.
        self.hub_history.forget_page(crate::app_invite::CONTACT_PAGE);
        self.close_sheet(cx);
        if let [peer] = chosen.as_slice() {
            self.open_joined_peer_chat(cx, peer);
        }
        match what {
            What::Message { from, id } => {
                crate::bg_jobs::send_off("forwarded", move || host::forward_message(&from, &id, &chosen));
            }
            What::Shared(Shared { text, files }) if files.is_empty() => {
                crate::bg_jobs::send_off("text_sent", move || host::send_text_to(&chosen, &text));
            }
            What::Shared(Shared { text, files }) => self.look_at_shared_files(cx, chosen, files, &text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_helpers::bubble_tests;

    #[test]
    fn whoever_is_chosen_stays_in_sight_while_searching() {
        let contact = |title: &str, key: &str| RosterEntry {
            title: title.into(),
            public_key_hex: key.into(),
            ..bubble_tests::contact()
        };
        let mut stranger = contact("Asha three", "a3");
        stranger.is_known = false;
        let mut blocked = contact("Asha four", "a4");
        blocked.is_blocked = true;
        let roster = || vec![contact("Ravi", "a1"), contact("Asha", "a2"), stranger.clone(), blocked.clone()];
        let mut forward = Forward::new(What::Message { from: "a9".into(), id: "m".into() });
        let names = |f: &Forward| f.people(roster()).into_iter().map(|(r, on)| (r.title, on)).collect::<Vec<_>>();
        assert_eq!(names(&forward), [("Ravi".into(), false), ("Asha".into(), false)]);
        forward.about = "a2".into();
        assert_eq!(names(&forward), [("Ravi".into(), false)]);
        forward.about.clear();
        forward.toggle("a1");
        forward.search = "ash".into();
        assert_eq!(names(&forward), [("Ravi".into(), true), ("Asha".into(), false)]);
        forward.toggle("A1");
        assert!(!forward.has_people());
        assert_eq!(names(&forward), [("Asha".into(), false)]);
    }

    #[test]
    fn a_long_shared_text_is_shown_shortened() {
        let shown = |text: &str| Forward::new(What::Shared(Shared { text: text.into(), files: Vec::new() })).shown();
        assert_eq!(shown("Tea at five"), "Tea at five");
        assert_eq!(shown(&"न".repeat(500)), format!("{}…", "न".repeat(160)));
    }
}
