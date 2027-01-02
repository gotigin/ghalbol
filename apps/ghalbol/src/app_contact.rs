//! Contacts: the lists of people and of blocked people, and renaming or removing the open contact
//! from the ⋮ menu of its chat.
use makepad_widgets::makepad_draw::text::selection::Cursor;
use makepad_widgets::*;
use ghalbol_core::host::{self, Mute, RosterEntry};
use crate::App;
use crate::app_chat_list::with_count;
use crate::chat_helpers::*;
use crate::menu_row::MenuRowWidgetRefExt;
use crate::{i18n, short_key, splash_f64, splash_string};

/// The page with the public key of the open chat.
pub(crate) const KEY_PAGE: &str = "contact_key";

/// The name a person gave to this contact. Without one the list shows a short key, which is no
/// name to start editing from.
pub(crate) fn given_name(contact: &RosterEntry) -> String {
    if contact.title == short_key(&contact.public_key_hex) {
        String::new()
    } else {
        contact.title.clone()
    }
}

/// The contacts, or the blocked people, by name.
fn people_of(roster: Vec<RosterEntry>, blocked: bool) -> Vec<RosterEntry> {
    let mut people: Vec<_> = roster
        .into_iter()
        .filter(|r| if blocked { r.is_blocked } else { r.is_known && !r.is_blocked })
        .collect();
    people.sort_by_cached_key(|r| r.title.to_lowercase());
    people
}

impl App {
    pub(crate) fn roster_entry_of(&self, peer: &str) -> Option<RosterEntry> {
        host::list_roster(&self.namespace)
            .unwrap_or_default()
            .into_iter()
            .find(|r| peer_public_key_eq(&r.public_key_hex, peer))
    }

    pub(crate) fn push_contact_texts(&self, cx: &mut Cx) {
        for (id, key) in [
            (ids!(menu_rename_button), "rename"),
            (ids!(menu_remove_button), "remove_contact"),
            (ids!(menu_key_button), "public_key"),
            (ids!(menu_share_button), "share_contact"),
            (ids!(menu_categories_button), "categories"),
            (ids!(categories_button), "categories"),
            (ids!(mute_hours_button), "mute_hours"),
            (ids!(mute_week_button), "mute_week"),
            (ids!(mute_always_button), "mute_always"),
        ] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
    }

    pub(crate) fn on_contact_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        for (id, page) in [
            (ids!(menu_rename_button), "rename"),
            (ids!(menu_remove_button), "remove_contact"),
            (ids!(menu_key_button), KEY_PAGE),
            (ids!(menu_share_button), crate::app_invite::CONTACT_PAGE),
        ] {
            if self.ui.menu_row(cx, id).clicked(actions) {
                self.set_chat_menu_open(cx, false);
                self.open_page(cx, page);
            }
        }
        if self.ui.menu_row(cx, ids!(menu_mute_button)).clicked(actions) {
            if self.roster_entry_of(&self.open_peer).is_some_and(|c| c.muted) {
                self.mute_open_chat(cx, Mute::Off);
            } else {
                let times = self.ui.widget(cx, ids!(menu_mute_times));
                times.set_visible(cx, !times.visible());
            }
        }
        for (id, mute) in [
            (ids!(mute_hours_button), Mute::EightHours),
            (ids!(mute_week_button), Mute::Week),
            (ids!(mute_always_button), Mute::Always),
        ] {
            if self.ui.menu_row(cx, id).clicked(actions) {
                self.mute_open_chat(cx, mute);
            }
        }
        if self.page == "rename"
            && self.ui.text_input(cx, ids!(alias_input)).returned(actions).is_some()
        {
            self.sheet_go(cx);
        }
    }

    fn mute_open_chat(&mut self, cx: &mut Cx, mute: Mute) {
        self.set_chat_menu_open(cx, false);
        if let Err(e) = host::set_muted(&self.namespace, &self.open_peer, mute) {
            self.show_chat_error(cx, e);
        }
        self.roster_ver = u64::MAX;
        self.refresh_roster(cx);
    }

    /// "Public key" of the open chat, also of somebody outside the contacts: comparing it is how a
    /// person makes sure who that is.
    pub(crate) fn show_contact_key(&mut self, cx: &mut Cx) {
        let Some(contact) = self.roster_entry_of(&self.open_peer) else {
            return;
        };
        let key = contact.public_key_hex;
        let algorithm = match host::key_algorithm(&key) {
            Ok(name) => i18n::trf("msg_algorithm_line", &[("name", name)]),
            Err(e) => i18n::shown_error(&e),
        };
        let body = format!("{}\n\n{algorithm}\n\n{key}", contact.title);
        self.sheet_peer = key;
        self.show_sheet(cx, KEY_PAGE, &i18n::tr("public_key"), body, &i18n::tr("copy_public_key"));
    }

    /// The button of that page.
    pub(crate) fn copy_contact_key(&mut self, cx: &mut Cx) {
        let told = match copy_to_clipboard(cx, &self.sheet_peer) {
            Ok(()) => format!("\u{2713} {}", i18n::tr("msg_public_key_copied")),
            Err(e) => i18n::shown_error(&e),
        };
        self.ui.button(cx, ids!(sheet_action)).set_text(cx, &told);
    }

    /// The rows of the ⋮ menu that are only for a contact: rename, share, remove, and "Hide my address".
    /// "Add" is only for the others.
    /// People outside the contacts never see the address, so there is nothing to switch for them.
    /// Where nothing would arrive there is no call, nobody to ask for old messages and nothing to mute or hide.
    pub(crate) fn sync_contact_rows(&mut self, cx: &mut Cx) {
        let contact = self.roster_entry_of(&self.open_peer).filter(|r| r.is_known);
        for id in [
            ids!(menu_rename_button),
            ids!(menu_remove_button),
            ids!(menu_categories_button),
        ] {
            self.ui.widget(cx, id).set_visible(cx, contact.is_some());
        }
        // A stolen account is nobody to recommend.
        let share = contact.as_ref().is_some_and(|c| !c.account_blocked);
        self.ui.widget(cx, ids!(menu_share_button)).set_visible(cx, share);
        let reached = !self.writes_to_nobody();
        for id in [ids!(menu_old_button), ids!(menu_hide_address), ids!(menu_mute_button)] {
            self.ui.widget(cx, id).set_visible(cx, reached && contact.is_some());
        }
        for id in [ids!(menu_call_button), ids!(menu_video_button)] {
            self.ui.widget(cx, id).set_visible(cx, reached);
        }
        let live = contact.as_ref().is_some_and(|c| reached && !c.is_blocked)
            && host::live_view(&self.open_peer).standing == host::LiveStanding::Off;
        self.ui.widget(cx, ids!(menu_live_button)).set_visible(cx, live);
        self.ui
            .widget(cx, ids!(menu_add_button))
            .set_visible(cx, contact.is_none());
        self.ui.widget(cx, ids!(menu_mute_times)).set_visible(cx, false);
        if let Some(c) = contact {
            self.show_categories_in_menu(cx, &c);
            let mute = if c.muted { "unmute_messages" } else { "mute_messages" };
            self.ui.button(cx, ids!(menu_mute_button)).set_text(cx, &i18n::tr(mute));
            self.ui
                .check_box(cx, ids!(contact_hide_address_switch))
                .set_active(cx, c.hide_address, Animate::No);
            // On a line of its own: a Latin name in front would turn an Arabic sentence around.
            let warning = format!("{}\n{}", c.title, i18n::tr("hide_address_warning"));
            self.ui
                .text_input(cx, ids!(contact_hide_address_warning_lbl))
                .set_text(cx, &warning);
        }
    }

    /// The Contacts tab: how many there are, and everybody by name. A tap opens the chat.
    pub(crate) fn show_contacts(&mut self, cx: &mut Cx, roster: &[RosterEntry]) {
        let people = people_of(roster.to_vec(), false);
        let title = with_count(&i18n::tr("contacts"), people.len());
        let chosen = self.categories.contacts;
        let rows: Vec<_> = people
            .into_iter()
            .filter(|r| chosen.is_none_or(|id| r.categories.contains(&id)))
            .map(|r| {
                let mark = chat_mark(&r);
                [r.title, r.public_key_hex, mark]
            })
            .collect();
        let now = ([title, i18n::tr("none")], rows);
        if self.contact_rows.as_ref() == Some(&now) {
            return;
        }
        script_eval!(cx, {
            mod.state.contacts = []
            mod.state.contacts_none = #(now.0[1].clone())
            ui.contacts_title_lbl.set_text(#(now.0[0].clone()))
            true
        });
        for [name, pk, mark] in now.1.iter().take(self.lists.contacts.of(now.1.len())) {
            script_eval!(cx, {
                mod.state.contacts.push({ name: #(name.clone()) pk: #(pk.clone()) mark: #(mark.clone()) })
                true
            });
        }
        script_eval!(cx, { ui.contacts_list.render() });
        self.contact_rows = Some(now);
    }

    /// The blocked people, each with its own Unblock.
    pub(crate) fn show_blocked(&mut self, cx: &mut Cx) {
        let people = people_of(host::list_roster(&self.namespace).unwrap_or_default(), true);
        let body = if people.is_empty() { i18n::tr("blocked_empty") } else { String::new() };
        self.show_sheet(cx, "blocked", &i18n::tr("blocked"), body, "");
        self.paint_people(cx);
    }

    /// The people on the page that is open, as far as they are drawn.
    pub(crate) fn paint_people(&mut self, cx: &mut Cx) {
        match self.page.as_str() {
            "blocked" => self.paint_blocked(cx),
            crate::app_forward::PAGE => self.paint_who_gets(cx),
            page if crate::app_categories::is_list(page) => self.paint_category_page(cx),
            _ => {}
        }
    }

    fn paint_blocked(&mut self, cx: &mut Cx) {
        let people = people_of(host::list_roster(&self.namespace).unwrap_or_default(), true);
        script_eval!(cx, {
            mod.state.people = []
            mod.state.people_action = #(i18n::tr("unblock"))
            true
        });
        let drawn = self.lists.people.of(people.len());
        for person in people.into_iter().take(drawn) {
            let (name, pk) = (person.title, person.public_key_hex);
            script_eval!(cx, {
                mod.state.people.push({ name: #(name) pk: #(pk) })
                true
            });
        }
        script_eval!(cx, { ui.sheet_copy.render() });
    }

    /// Somebody was chosen on the Contacts tab or on a page of people.
    pub(crate) fn sync_person(&mut self, cx: &mut Cx) {
        let gen_val = script_eval!(cx, { mod.state.person_gen });
        let chosen = splash_f64(cx, gen_val);
        if chosen == self.seen_person || chosen == 0.0 {
            return;
        }
        self.seen_person = chosen;
        let peer = script_eval!(cx, { mod.state.person });
        let peer = splash_string(cx, peer);
        if self.page.is_empty() {
            self.open_joined_peer_chat(cx, &peer);
        } else if self.page == "blocked" {
            match host::set_blocked(&self.namespace, &peer, false) {
                Ok(()) => self.open_page(cx, "blocked"),
                Err(e) => self.sync_sheet_body_text(cx, &i18n::shown_error(&e)),
            }
        } else if self.page == crate::app_forward::PAGE {
            self.toggle_who_gets(cx, &peer);
        } else if crate::app_categories::is_list(&self.page) {
            self.tap_category_row(cx, &peer);
        }
    }

    /// The sheet of `page` ("rename", "remove_contact" or "block") for the open chat.
    pub(crate) fn show_contact_sheet(&mut self, cx: &mut Cx, page: &str) {
        let Some(contact) = self.roster_entry_of(&self.open_peer) else {
            return;
        };
        self.sheet_peer = contact.public_key_hex.clone();
        if page == "rename" {
            self.show_sheet(cx, page, &i18n::tr("rename"), String::new(), &i18n::tr("save_short"));
            self.fill_contact_name(cx);
            self.name_focus_in = 2;
            let _ = cx.new_next_frame();
        } else if page == "block" {
            let block = i18n::tr("block");
            let way_back = ["contacts", "blocked", "unblock"].map(i18n::tr).join(" → ");
            let body = format!("{}\n\n{way_back}", i18n::trf("block_body", &[("name", &contact.title)]));
            self.show_sheet(cx, page, &block, body, &block);
        } else {
            let body = i18n::trf("remove_contact_body", &[("name", &contact.title)]);
            let remove = i18n::tr("remove_contact");
            self.show_sheet(cx, page, &remove, body, &remove);
        }
    }

    /// Put the present name of the sheet's contact into the name field, never the one typed last.
    pub(crate) fn fill_contact_name(&mut self, cx: &mut Cx) {
        self.add_alias = self
            .roster_entry_of(&self.sheet_peer)
            .map(|c| given_name(&c))
            .unwrap_or_default();
        self.ui
            .text_input(cx, ids!(alias_input))
            .set_text(cx, &self.add_alias);
    }

    /// The person came to type a name: the cursor waits behind the present one.
    pub(crate) fn focus_name_field(&mut self, cx: &mut Cx) {
        if self.name_focus_in == 0 {
            return;
        }
        self.name_focus_in -= 1;
        if self.name_focus_in > 0 {
            let _ = cx.new_next_frame();
        } else if self.page == "rename" || self.page == crate::app_categories::NAME {
            let field = self.ui.text_input(cx, ids!(alias_input));
            let end = Cursor { index: field.text().len(), prefer_next_row: false };
            field.set_cursor(cx, end, false);
            field.set_key_focus(cx);
        }
    }

    /// The button of the open "rename", "remove_contact" or "block" sheet.
    pub(crate) fn contact_sheet_go(&mut self, cx: &mut Cx, page: &str) -> Result<(), String> {
        let peer = self.sheet_peer.clone();
        if page == "rename" {
            let name = self.add_alias.trim().to_string();
            if name.is_empty() {
                // Nobody loses their name: the present one is back in the field.
                self.fill_contact_name(cx);
                self.name_focus_in = 2;
                let _ = cx.new_next_frame();
                return Ok(());
            }
            host::rename_contact(&self.namespace, &peer, &name)?;
            self.close_sheet(cx);
            self.show_open_title(cx);
        } else if page == "block" {
            host::set_blocked(&self.namespace, &peer, true)?;
            self.close_sheet(cx);
            self.close_open_room(cx);
        } else {
            host::remove_contact(&self.namespace, &peer)?;
            self.close_sheet(cx);
            self.close_open_room(cx);
            self.drafts.retain(|key, _| !peer_public_key_eq(key, &peer));
            self.hub_history.forget_chat(&peer);
        }
        Ok(())
    }

    /// The open chat again, with its present name in the bar and in the quotes.
    fn show_open_title(&mut self, cx: &mut Cx) {
        self.show_chat_title(cx);
        self.refresh_transcript(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(key: &str, title: &str, is_known: bool, is_blocked: bool) -> RosterEntry {
        RosterEntry {
            public_key_hex: key.into(),
            title: title.into(),
            preview: String::new(),
            unread: 0,
            is_known,
            is_blocked,
            availability: String::new(),
            hide_address: false,
            your_turn: false,
            muted: false,
            account_blocked: false,
            categories: Vec::new(),
        }
    }

    #[test]
    fn a_blocked_or_unknown_person_is_not_among_the_contacts() {
        let roster = vec![
            person("02aa", "ravi", true, false),
            person("02bb", "Asha", true, false),
            person("02cc", "Kim", true, true),
            person("02dd", "Lee", false, false),
            person("02ee", "Bo", false, true),
        ];
        let names = |blocked| {
            people_of(roster.clone(), blocked).into_iter().map(|r| r.title).collect::<Vec<_>>()
        };
        assert_eq!(names(false), ["Asha", "ravi"]);
        assert_eq!(names(true), ["Bo", "Kim"]);
    }

    #[test]
    fn a_short_key_is_not_offered_as_a_name() {
        let key = "02".repeat(33);
        let contact = |title: &str| person(&key, title, true, false);
        assert_eq!(given_name(&contact("Sam")), "Sam");
        assert_eq!(given_name(&contact(&short_key(&key))), "");
    }
}
