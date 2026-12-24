//! Rename and remove the open contact, from the ⋮ menu of its chat.
use makepad_widgets::makepad_draw::text::selection::Cursor;
use makepad_widgets::*;
use ghalbol_core::host::{self, RosterEntry};
use crate::App;
use crate::chat_helpers::*;
use crate::{i18n, short_key};

/// The name a person gave to this contact. Without one the list shows a short key, which is no
/// name to start editing from.
fn given_name(contact: &RosterEntry) -> String {
    if contact.title == short_key(&contact.public_key_hex) {
        String::new()
    } else {
        contact.title.clone()
    }
}

impl App {
    fn roster_entry_of(&self, peer: &str) -> Option<RosterEntry> {
        host::list_roster(&self.namespace)
            .unwrap_or_default()
            .into_iter()
            .find(|r| peer_public_key_eq(&r.public_key_hex, peer))
    }

    pub(crate) fn push_contact_texts(&self, cx: &mut Cx) {
        for (id, key) in [
            (ids!(menu_rename_button), "rename"),
            (ids!(menu_remove_button), "remove_contact"),
        ] {
            self.ui.button(cx, id).set_text(cx, &i18n::tr(key));
        }
    }

    pub(crate) fn on_contact_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        for (id, page) in [
            (ids!(menu_rename_button), "rename"),
            (ids!(menu_remove_button), "remove_contact"),
        ] {
            if self.ui.button(cx, id).clicked(actions) {
                self.set_chat_menu_open(cx, false);
                self.open_page(cx, page);
            }
        }
        if self.page == "rename"
            && self.ui.text_input(cx, ids!(alias_input)).returned(actions).is_some()
        {
            self.sheet_go(cx);
        }
    }

    /// The rows of the ⋮ menu that are only for a contact: rename, remove, and "Hide my address".
    /// People outside the contacts never see the address, so there is nothing to switch for them.
    pub(crate) fn sync_contact_rows(&mut self, cx: &mut Cx) {
        let contact = self.roster_entry_of(&self.open_peer).filter(|r| r.is_known);
        for id in [
            ids!(menu_rename_button),
            ids!(menu_remove_button),
            ids!(menu_hide_address),
        ] {
            self.ui.widget(cx, id).set_visible(cx, contact.is_some());
        }
        if let Some(c) = contact {
            self.ui
                .check_box(cx, ids!(contact_hide_address_switch))
                .set_active(cx, c.hide_address, Animate::No);
            let warning = format!("{}: {}", c.title, i18n::tr("hide_address_warning"));
            self.ui
                .text_input(cx, ids!(contact_hide_address_warning_lbl))
                .set_text(cx, &warning);
        }
    }

    /// The sheet of `page` ("rename" or "remove_contact") for the open chat.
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
        } else if self.page == "rename" {
            let field = self.ui.text_input(cx, ids!(alias_input));
            let end = Cursor { index: field.text().len(), prefer_next_row: false };
            field.set_cursor(cx, end, false);
            field.set_key_focus(cx);
        }
    }

    /// The button of the open "rename" or "remove_contact" sheet.
    pub(crate) fn contact_sheet_go(&mut self, cx: &mut Cx, page: &str) -> Result<(), String> {
        let peer = self.sheet_peer.clone();
        if page == "rename" {
            let name = self.add_alias.trim().to_string();
            if name.is_empty() {
                return Ok(());
            }
            host::rename_contact(&self.namespace, &peer, &name)?;
            self.close_sheet(cx);
            self.show_open_title(cx);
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
        let Some(title) = roster_title_for_key(&self.roster_rows, &self.open_peer)
            .or_else(|| self.roster_entry_of(&self.open_peer).map(|c| c.title))
        else {
            return;
        };
        let label = title.clone();
        script_eval!(cx, {
            mod.state.selected_title = #(title)
            ui.chat_title_label.set_text(#(label))
        });
        self.refresh_transcript(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_key_is_not_offered_as_a_name() {
        let key = "02".repeat(33);
        let contact = |title: &str| RosterEntry {
            public_key_hex: key.clone(),
            title: title.into(),
            preview: String::new(),
            unread: 0,
            is_known: true,
            is_blocked: false,
            availability: String::new(),
            hide_address: false,
        };
        assert_eq!(given_name(&contact("Sam")), "Sam");
        assert_eq!(given_name(&contact(&short_key(&key))), "");
    }
}
