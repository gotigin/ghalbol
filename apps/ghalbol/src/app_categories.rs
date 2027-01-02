//! The person's own categories of contacts: the pages where they are made, named and filled, and
//! the buttons that choose one above the chats and above the contacts.
//!
//! In the texts they are never called groups: a group is a chat of several people.

use ghalbol_core::host::{self, Category, RosterEntry};
use makepad_widgets::*;

use crate::App;
use crate::app_chat_list::{ListFilter, bring_into_sight, with_count};
use crate::chat_helpers::*;
use crate::menu_row::{self, MenuRowWidgetRefExt};
use crate::{i18n, splash_f64, splash_string};

/// All categories.
pub(crate) const ALL: &str = "categories";
/// The contacts of one, [`Categories::open`].
pub(crate) const ONE: &str = "category";
pub(crate) const NAME: &str = "category_name";
pub(crate) const REMOVE: &str = "category_remove";
/// Those of the open chat's contact.
pub(crate) const OF_CONTACT: &str = "contact_categories";

/// In front of a category in the list of all.
const SIGN: &str = "\u{f02b}";

/// Lists whose field at the top takes the name of a new category. It stays in sight while the list
/// below moves. The other lists search with it.
pub(crate) fn names_new(page: &str) -> bool {
    matches!(page, ALL | OF_CONTACT)
}

/// Pages that choose from a list, with their title beside Back.
pub(crate) fn is_list(page: &str) -> bool {
    matches!(page, ALL | ONE | OF_CONTACT)
}

pub(crate) fn is_page(page: &str) -> bool {
    is_list(page) || matches!(page, NAME | REMOVE)
}

/// What the pages and the buttons keep.
#[derive(Default)]
pub(crate) struct Categories {
    /// The one that [`ONE`], [`NAME`] and [`REMOVE`] are about.
    open: u32,
    /// Who was in it when its page opened. They stand first, and nobody jumps when tapped.
    first: Vec<String>,
    search: String,
    /// The Contacts tab shows only these.
    pub contacts: Option<u32>,
    /// The buttons as drawn, above the chats and above the contacts: number, words, chosen.
    drawn: [Vec<(String, String, bool)>; 2],
    /// The one chosen above the contacts as last brought into sight: it, the width of the strip,
    /// its own width.
    in_sight: (Option<u32>, f64, f64),
    seen: f64,
}

/// A contact that is in category `id`.
pub(crate) fn is_in(row: &RosterEntry, id: u32) -> bool {
    row.is_known && !row.is_blocked && row.categories.contains(&id)
}

fn count(roster: &[RosterEntry], id: u32) -> usize {
    roster.iter().filter(|r| is_in(r, id)).count()
}

/// The names of the categories of a contact, for the ⋮ menu.
fn names_of(contact: &RosterEntry, all: &[Category]) -> String {
    let names: Vec<_> = all.iter().filter(|c| contact.categories.contains(&c.id)).map(|c| c.name.as_str()).collect();
    names.join(", ")
}

/// Who can be put into the category: contacts that fit the search, by name, `first` before the
/// others.
fn people(roster: Vec<RosterEntry>, first: &[String], search: &str) -> Vec<RosterEntry> {
    let search = search.trim().to_lowercase();
    let mut people: Vec<_> = roster
        .into_iter()
        .filter(|r| r.is_known && !r.is_blocked && r.title.to_lowercase().contains(&search))
        .collect();
    people.sort_by_cached_key(|r| (!first.contains(&r.public_key_hex), r.title.to_lowercase()));
    people
}

impl App {
    fn open_category(&self) -> Option<Category> {
        host::categories(&self.namespace).into_iter().find(|c| c.id == self.categories.open)
    }

    fn roster_now(&self) -> Vec<RosterEntry> {
        host::list_roster(&self.namespace).unwrap_or_default()
    }

    /// The lists and the buttons follow a change.
    fn categories_changed(&mut self, cx: &mut Cx) {
        self.roster_ver = u64::MAX;
        self.contact_rows = None;
        self.refresh_roster(cx);
    }

    pub(crate) fn open_category_page(&mut self, cx: &mut Cx, page: &str) {
        let title = i18n::tr("categories");
        let about_one = matches!(page, ONE | NAME | REMOVE);
        let category = self.open_category();
        // Back can lead to one that was removed.
        let (page, category) = match category {
            Some(c) if about_one => (page, c),
            _ if about_one => (ALL, Category { id: 0, name: String::new() }),
            _ => (page, Category { id: 0, name: String::new() }),
        };
        match page {
            ONE => {
                let roster = self.roster_now();
                let members = roster.into_iter().filter(|r| is_in(r, category.id)).map(|r| r.public_key_hex);
                self.categories.first = members.collect();
                self.categories.search.clear();
                self.show_sheet(cx, page, &category.name, String::new(), "");
                self.ui.button(cx, ids!(category_name_button)).set_text(cx, &i18n::tr("rename"));
                self.ui.button(cx, ids!(category_remove_button)).set_text(cx, &i18n::tr("remove"));
            }
            NAME => {
                self.show_sheet(cx, page, &i18n::tr("rename"), String::new(), &i18n::tr("save_short"));
                self.ui.text_input(cx, ids!(alias_input)).set_text(cx, &category.name);
                self.name_focus_in = 2;
                let _ = cx.new_next_frame();
            }
            REMOVE => {
                let body = i18n::tr("category_remove_body");
                self.show_sheet(cx, page, &category.name, body, &i18n::tr("remove"));
            }
            OF_CONTACT => {
                let Some(contact) = self.roster_entry_of(&self.open_peer).filter(|r| r.is_known) else {
                    return;
                };
                self.sheet_peer = contact.public_key_hex;
                self.show_sheet(cx, page, &contact.title, String::new(), &i18n::tr("add_short"));
            }
            _ => self.show_sheet(cx, ALL, &title, String::new(), &i18n::tr("add_short")),
        }
        if page == NAME {
            self.ui.text_input(cx, ids!(alias_input)).set_empty_text(cx, i18n::tr("new_category"));
        }
        if is_list(page) {
            self.ui.text_input(cx, ids!(people_search)).set_text(cx, "");
            let title = if page == ONE { category.name } else { title };
            self.ui.label(cx, ids!(people_title)).set_text(cx, &title);
            self.paint_category_page(cx);
        }
    }

    /// The rows of a page that [`is_list`].
    pub(crate) fn paint_category_page(&mut self, cx: &mut Cx) {
        let roster = self.roster_now();
        let all = host::categories(&self.namespace);
        let mut body = String::new();
        let chosen = |on: bool| if on { menu_row::CHOSEN } else { menu_row::NOT_CHOSEN };
        let rows: Vec<(&str, String, String, bool)> = match self.page.as_str() {
            ONE => {
                let open = self.categories.open;
                let people = people(roster, &self.categories.first, &self.categories.search);
                if people.is_empty() {
                    body = i18n::tr(if self.categories.search.trim().is_empty() { "none" } else { "no_matches" });
                }
                let drawn = self.lists.people.of(people.len());
                let row = |r: RosterEntry| {
                    let on = is_in(&r, open);
                    (chosen(on), marked_title(&r), r.public_key_hex, on)
                };
                people.into_iter().take(drawn).map(row).collect()
            }
            OF_CONTACT => {
                let contact = roster.into_iter().find(|r| peer_public_key_eq(&r.public_key_hex, &self.sheet_peer));
                let Some(contact) = contact else { return };
                body = format!("{}\n{}", contact.title, i18n::tr("categories_body"));
                let on = |c: &Category| contact.categories.contains(&c.id);
                all.iter().map(|c| (chosen(on(c)), c.name.clone(), c.id.to_string(), on(c))).collect()
            }
            _ => {
                body = i18n::tr("categories_body");
                all.iter()
                    .map(|c| (SIGN, with_count(&c.name, count(&roster, c.id)), c.id.to_string(), false))
                    .collect()
            }
        };
        script_eval!(cx, {
            mod.state.people_action = "choose"
            mod.state.people = []
            mod.state.sheet_body = #(body.clone())
            true
        });
        for (sign, name, id, on) in rows {
            script_eval!(cx, {
                mod.state.people.push({ sign: #(sign) name: #(name) pk: #(id) on: #(on) })
                true
            });
        }
        script_eval!(cx, { ui.sheet_copy.render() });
        self.sync_sheet_body_text(cx, &body);
    }

    /// A row of such a page was tapped.
    pub(crate) fn tap_category_row(&mut self, cx: &mut Cx, row: &str) {
        let id = row.parse().unwrap_or_default();
        let (contact, category) = match self.page.as_str() {
            ONE => (row.to_string(), self.categories.open),
            OF_CONTACT => (self.sheet_peer.clone(), id),
            _ => {
                self.categories.open = id;
                self.open_page(cx, ONE);
                return;
            }
        };
        let was_in = self.roster_entry_of(&contact).is_some_and(|r| r.categories.contains(&category));
        match host::set_in_category(&self.namespace, &contact, category, !was_in) {
            Ok(()) => {
                self.categories_changed(cx);
                self.paint_category_page(cx);
            }
            Err(e) => self.sync_sheet_body_text(cx, &i18n::shown_error(&e)),
        }
    }

    /// The button of the open page.
    pub(crate) fn category_sheet_go(&mut self, cx: &mut Cx) {
        let new = names_new(&self.page);
        let field = self.ui.text_input(cx, if new { ids!(people_search) } else { ids!(alias_input) });
        let name = field.text().trim().to_string();
        if name.is_empty() && self.page != REMOVE {
            field.set_key_focus(cx);
            return;
        }
        let ns = self.namespace.clone();
        let open = self.categories.open;
        let done = match self.page.as_str() {
            NAME => host::rename_category(&ns, open, &name),
            REMOVE => host::delete_category(&ns, open),
            OF_CONTACT => host::add_category(&ns, &name).and_then(|id| host::set_in_category(&ns, &self.sheet_peer, id, true)),
            _ => host::add_category(&ns, &name).map(|id| self.categories.open = id),
        };
        if let Err(e) = done {
            let told = if e == host::CATEGORY_EXISTS { i18n::tr("category_exists") } else { i18n::shown_error(&e) };
            self.say_on_new_page(cx, &told);
            return;
        }
        self.categories_changed(cx);
        match self.page.as_str() {
            OF_CONTACT => {
                field.set_text(cx, "");
                self.paint_category_page(cx);
            }
            NAME => {
                self.navigate_back(cx, false);
            }
            REMOVE => {
                self.hub_history.forget_page(ONE);
                self.hub_history.forget_page(NAME);
                self.navigate_back(cx, false);
            }
            // The new one is open at once, to put people into it.
            _ => {
                field.set_text(cx, "");
                self.open_page(cx, ONE);
            }
        }
    }

    pub(crate) fn on_category_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(categories_button)).clicked(actions) {
            self.open_page(cx, ALL);
        }
        if self.ui.menu_row(cx, ids!(menu_categories_button)).clicked(actions) {
            self.set_chat_menu_open(cx, false);
            self.open_page(cx, OF_CONTACT);
        }
        if self.page == ONE {
            for (button, page) in [(ids!(category_name_button), NAME), (ids!(category_remove_button), REMOVE)] {
                if self.ui.button(cx, button).clicked(actions) {
                    self.open_page(cx, page);
                }
            }
            if let Some(text) = self.ui.text_input(cx, ids!(people_search)).changed(actions) {
                self.categories.search = text;
                self.lists.people = Default::default();
                self.paint_category_page(cx);
            }
        }
        let returned = |id| self.ui.text_input(cx, id).returned(actions).is_some();
        if (names_new(&self.page) && returned(ids!(people_search))) || (self.page == NAME && returned(ids!(alias_input))) {
            self.sheet_go(cx);
        }
    }

    /// What the field above a list is for.
    pub(crate) fn show_list_field_hint(&mut self, cx: &mut Cx, page: &str) {
        let hint = if names_new(page) { "new_category" } else { "search_chats" };
        self.ui.text_input(cx, ids!(people_search)).set_empty_text(cx, i18n::tr(hint));
    }

    /// The row in the ⋮ menu says which ones the contact is in.
    pub(crate) fn show_categories_in_menu(&self, cx: &mut Cx, contact: &RosterEntry) {
        let names = names_of(contact, &host::categories(&self.namespace));
        let word = i18n::tr("categories");
        let text = if names.is_empty() { word } else { format!("{word} · {names}") };
        self.ui.button(cx, ids!(menu_categories_button)).set_text(cx, &text);
    }

    /// The buttons above the chats and above the contacts. Without categories there are none.
    pub(crate) fn show_category_chips(&mut self, cx: &mut Cx, roster: &[RosterEntry]) {
        let all = host::categories(&self.namespace);
        let is_there = |id: u32| all.iter().any(|c| c.id == id);
        if matches!(self.filter, ListFilter::Category(id) if !is_there(id)) {
            self.filter = ListFilter::All;
        }
        self.categories.contacts = self.categories.contacts.filter(|id| is_there(*id));
        let chips = |chosen: &dyn Fn(u32) -> bool| -> Vec<(String, String, bool)> {
            all.iter().map(|c| (c.id.to_string(), with_count(&c.name, count(roster, c.id)), chosen(c.id))).collect()
        };
        let chats = chips(&|id| self.filter == ListFilter::Category(id));
        let mut contacts = chips(&|id| self.categories.contacts == Some(id));
        if !contacts.is_empty() {
            contacts.insert(0, (String::new(), i18n::tr("filter_all"), self.categories.contacts.is_none()));
        }
        if self.categories.drawn[0] != chats {
            script_eval!(cx, { mod.state.chat_categories = [] true });
            for (id, name, on) in chats.clone() {
                script_eval!(cx, { mod.state.chat_categories.push({ id: #(id) name: #(name) on: #(on) }) true });
            }
            script_eval!(cx, { ui.filter_own.render() });
            self.categories.drawn[0] = chats;
        }
        if self.categories.drawn[1] != contacts {
            script_eval!(cx, { mod.state.contact_categories = [] true });
            for (id, name, on) in contacts.clone() {
                script_eval!(cx, { mod.state.contact_categories.push({ id: #(id) name: #(name) on: #(on) }) true });
            }
            script_eval!(cx, { ui.contacts_own.render() });
            self.ui.widget(cx, ids!(contacts_filters)).set_visible(cx, !contacts.is_empty());
            self.categories.drawn[1] = contacts;
        }
    }

    /// The screens were set anew, or are wiped: the buttons have to be drawn again.
    pub(crate) fn forget_category_chips(&mut self, cx: &mut Cx) {
        self.categories.drawn = Default::default();
        script_eval!(cx, {
            mod.state.chat_categories = []
            mod.state.contact_categories = []
            ui.filter_own.render()
            ui.contacts_own.render()
        });
        self.ui.widget(cx, ids!(contacts_filters)).set_visible(cx, false);
    }

    /// The button of a category among the filters, once it is drawn.
    pub(crate) fn category_chip(&self, cx: &mut Cx, id: u32) -> Option<Rect> {
        let at = self.categories.drawn[0].iter().position(|(c, ..)| *c == id.to_string())?;
        self.chip_at(cx, ids!(filter_own), at)
    }

    fn chip_at(&self, cx: &mut Cx, buttons: &[LiveId], at: usize) -> Option<Rect> {
        Some(self.ui.view(cx, buttons).borrow()?.children.get(at)?.1.area().rect(cx))
    }

    /// The chosen button above the contacts shows whole, like the one above the chats
    /// (`show_chosen_filter`).
    pub(crate) fn show_chosen_category(&mut self, cx: &mut Cx) {
        let Some(at) = self.categories.drawn[1].iter().position(|(.., on)| *on).filter(|_| self.hub_tab == 1) else {
            return;
        };
        let (Some(first), Some(chip)) = (self.chip_at(cx, ids!(contacts_own), 0), self.chip_at(cx, ids!(contacts_own), at)) else {
            return;
        };
        let strip = self.ui.view(cx, ids!(contacts_filters));
        let now = (self.categories.contacts, strip.area().rect(cx).size.x, chip.size.x);
        if now != self.categories.in_sight && bring_into_sight(cx, &strip, first, chip) {
            self.categories.in_sight = now;
        }
    }

    /// One of these buttons was tapped.
    pub(crate) fn sync_category_chip(&mut self, cx: &mut Cx) {
        let tapped = script_eval!(cx, { mod.state.category_gen });
        let tapped = splash_f64(cx, tapped);
        if tapped == self.categories.seen {
            return;
        }
        self.categories.seen = tapped;
        let id = script_eval!(cx, { mod.state.category });
        let id = splash_string(cx, id).parse().ok();
        if self.hub_tab == 1 {
            self.categories.contacts = id;
            self.lists.contacts = Default::default();
            self.ui.view(cx, ids!(contacts_scroll)).set_scroll_pos(cx, dvec2(0.0, 0.0));
            self.categories_changed(cx);
        } else if let Some(id) = id {
            self.choose_filter(cx, ListFilter::Category(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_helpers::bubble_tests;

    fn contact(title: &str, categories: &[u32]) -> RosterEntry {
        RosterEntry {
            title: title.into(),
            public_key_hex: title.into(),
            categories: categories.into(),
            ..bubble_tests::contact()
        }
    }

    #[test]
    fn whoever_was_in_it_stands_first_also_after_a_tap() {
        let roster = vec![contact("Ravi", &[7]), contact("bo", &[]), contact("Asha", &[]), contact("Zoe", &[7])];
        let first = ["Ravi".to_string(), "Zoe".to_string()];
        let names = |search: &str| people(roster.clone(), &first, search).into_iter().map(|r| r.title).collect::<Vec<_>>();
        assert_eq!(names(""), ["Ravi", "Zoe", "Asha", "bo"]);
        assert_eq!(names(" A"), ["Ravi", "Asha"]);
    }

    #[test]
    fn blocked_people_and_strangers_are_in_no_category() {
        let mut blocked = contact("Kim", &[7]);
        blocked.is_blocked = true;
        let mut stranger = contact("Lee", &[7]);
        stranger.is_known = false;
        let roster = [contact("Ravi", &[7, 8]), contact("Asha", &[8]), blocked, stranger];
        assert_eq!((count(&roster, 7), count(&roster, 8), count(&roster, 9)), (1, 2, 0));
    }

    #[test]
    fn the_menu_names_them_in_the_order_of_the_list() {
        let all = [(8, "Work"), (7, "Family")].map(|(id, name)| Category { id, name: name.into() });
        assert_eq!(names_of(&contact("Ravi", &[7, 8]), &all), "Work, Family");
        assert_eq!(names_of(&contact("Ravi", &[5]), &all), "", "a removed one");
    }
}
