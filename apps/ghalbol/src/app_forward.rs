//! Pass something on: the page where the person chooses who gets it.

use ghalbol_core::host::{self, RosterEntry};
use makepad_widgets::*;

use crate::App;
use crate::chat_helpers::*;
use crate::{i18n, menu_row};

pub(crate) const PAGE: &str = "send_to";

/// A message to pass on, and who was chosen so far.
pub(crate) struct Forward {
    from: String,
    message: String,
    chosen: Vec<String>,
    search: String,
}

impl Forward {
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
            .filter(|r| r.is_known && !r.is_blocked)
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
        self.release_composer_key_focus(cx);
        self.forward = Some(Forward {
            from: self.open_peer.clone(),
            message: id.to_string(),
            chosen: Vec::new(),
            search: String::new(),
        });
        self.ui.text_input(cx, ids!(people_search)).set_text(cx, "");
        let title = i18n::tr("forward");
        self.ui.label(cx, ids!(people_title)).set_text(cx, &title);
        self.show_sheet(cx, PAGE, &title, String::new(), &i18n::tr("send"));
        self.paint_who_gets(cx);
    }

    fn paint_who_gets(&mut self, cx: &mut Cx) {
        let Some(forward) = &self.forward else {
            return;
        };
        let people = forward.people(host::list_roster(&self.namespace).unwrap_or_default());
        let body = match (people.is_empty(), forward.search.is_empty()) {
            (false, _) => String::new(),
            (true, true) => i18n::tr("none"),
            (true, false) => i18n::tr("no_matches"),
        };
        script_eval!(cx, {
            mod.state.people_action = "choose"
            mod.state.people = []
            mod.state.sheet_body = #(body)
            true
        });
        for (person, on) in people {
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

    /// Send, and go to the chat of the one person who gets it, or back.
    pub(crate) fn forward_now(&mut self, cx: &mut Cx) {
        let Some(Forward { from, message, chosen, .. }) = self.forward.take_if(|f| f.has_people()) else {
            return;
        };
        self.close_sheet(cx);
        if let [peer] = chosen.as_slice() {
            self.open_joined_peer_chat(cx, peer);
        }
        crate::bg_jobs::send_off("forwarded", move || host::forward_message(&from, &message, &chosen));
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
        let mut forward =
            Forward { from: "a9".into(), message: "m".into(), chosen: Vec::new(), search: String::new() };
        let names = |f: &Forward| f.people(roster()).into_iter().map(|(r, on)| (r.title, on)).collect::<Vec<_>>();
        assert_eq!(names(&forward), [("Ravi".into(), false), ("Asha".into(), false)]);
        forward.toggle("a1");
        forward.search = "ash".into();
        assert_eq!(names(&forward), [("Ravi".into(), true), ("Asha".into(), false)]);
        forward.toggle("A1");
        assert!(!forward.has_people());
        assert_eq!(names(&forward), [("Asha".into(), false)]);
    }
}
