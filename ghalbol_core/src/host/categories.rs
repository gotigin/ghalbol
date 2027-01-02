//! The person's own categories of contacts ([`crate::categories`]).

use super::cfg;
pub use crate::categories::Category;
use crate::contacts_v1;
use crate::preferences_v1::{self, sanitize_peer_display_alias};

/// In the order they were made.
pub fn categories(app_namespace: &str) -> Vec<Category> {
    preferences_v1::categories_get(&cfg(app_namespace)).unwrap_or_default()
}

/// Make a category. Returns its number, or that of the one that has this name already.
pub fn add_category(app_namespace: &str, name: &str) -> Result<u32, String> {
    let name = sanitize_peer_display_alias(name).ok_or("category name empty")?;
    preferences_v1::categories_update(&cfg(app_namespace), |all| {
        if let Some(here) = all.iter().find(|c| c.is_called(&name)) {
            return here.id;
        }
        let new = Category::new(name, all);
        let id = new.id;
        all.push(new);
        id
    })
    .map_err(|e| e.to_string())
}

/// What [`rename_category`] says when another category has the name.
pub const CATEGORY_EXISTS: &str = "You already have a category with this name.";

pub fn rename_category(app_namespace: &str, id: u32, name: &str) -> Result<(), String> {
    let name = sanitize_peer_display_alias(name).ok_or("category name empty")?;
    preferences_v1::categories_update(&cfg(app_namespace), |all| {
        if all.iter().any(|c| c.id != id && c.is_called(&name)) {
            return Err(CATEGORY_EXISTS.to_string());
        }
        all.iter_mut().filter(|c| c.id == id).for_each(|c| c.name = name.clone());
        Ok(())
    })
    .map_err(|e| e.to_string())?
}

/// Delete a category. Its contacts stay.
pub fn delete_category(app_namespace: &str, id: u32) -> Result<(), String> {
    preferences_v1::categories_update(&cfg(app_namespace), |all| all.retain(|c| c.id != id))
        .map_err(|e| e.to_string())?;
    contacts_v1::empty_category(app_namespace, id).map_err(|e| e.to_string())
}

/// Put a contact into a category, or take it out. The contact is not told.
pub fn set_in_category(app_namespace: &str, public_key_hex: &str, id: u32, is_in: bool) -> Result<(), String> {
    let pk = super::require_contact_pk(public_key_hex)?;
    contacts_v1::set_contact_category(app_namespace, &pk, id, is_in).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contacts_v1::SavedContact;
    use crate::host;

    const NS: &str = "test.categories";
    const AMINA: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";
    const RAVI: &str = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";

    fn signed_in() -> crate::dm_event_handler::tests::IsolatedStore {
        let store = crate::dm_event_handler::tests::isolated_store(NS);
        let me = crate::create_or_unlock_identity_v1(&cfg(NS), "pw").unwrap();
        crate::session_runtime::install_unlocked_identity(me).unwrap();
        host::add_contact(NS, AMINA, Some("Amina")).unwrap();
        host::add_contact(NS, RAVI, Some("Ravi")).unwrap();
        store
    }

    /// The names of the categories `key` is in.
    fn of(key: &str) -> Vec<String> {
        let all = categories(NS);
        let roster = host::list_roster(NS).unwrap();
        let contact = roster.iter().find(|r| r.public_key_hex == key).unwrap();
        contact.categories.iter().filter_map(|id| Some(all.iter().find(|c| c.id == *id)?.name.clone())).collect()
    }

    #[test]
    fn a_contact_is_in_none_one_or_several() {
        let _store = signed_in();
        let family = add_category(NS, " Family ").unwrap();
        let work = add_category(NS, "Work").unwrap();
        assert_eq!(add_category(NS, "family").unwrap(), family, "one of this name is enough");
        assert!(add_category(NS, "  ").is_err());
        for id in [family, work, work] {
            set_in_category(NS, AMINA, id, true).unwrap();
        }
        assert_eq!(of(AMINA), ["Family", "Work"]);
        assert!(of(RAVI).is_empty());

        assert_eq!(rename_category(NS, work, "FAMILY").unwrap_err(), CATEGORY_EXISTS);
        rename_category(NS, work, "Office").unwrap();
        rename_category(NS, family, "FAMILY").unwrap();
        assert_eq!(of(AMINA), ["FAMILY", "Office"]);

        // What else happens to a contact takes it out of none.
        host::rename_contact(NS, AMINA, "Amina K").unwrap();
        contacts_v1::record_inbound_preview(NS, AMINA, "hi", true, None).unwrap();
        host::set_blocked(NS, AMINA, true).unwrap();
        host::set_blocked(NS, AMINA, false).unwrap();
        assert_eq!(of(AMINA), ["FAMILY", "Office"]);

        set_in_category(NS, AMINA, family, false).unwrap();
        assert_eq!(of(AMINA), ["Office"]);
        delete_category(NS, work).unwrap();
        assert_eq!(host::list_roster(NS).unwrap().len(), 2, "the contacts stay");
        assert!(host::list_roster(NS).unwrap().iter().all(|r| r.categories.is_empty()));
        assert_eq!(categories(NS).len(), 1);
    }

    #[test]
    fn nothing_of_them_is_readable_on_disk_or_in_a_contacts_file() {
        let _store = signed_in();
        let id = add_category(NS, "Troublemakers").unwrap();
        set_in_category(NS, AMINA, id, true).unwrap();
        let disk = std::fs::read(preferences_v1::preferences_v1_path(&cfg(NS)).unwrap()).unwrap();
        let (file, _) = host::export_contacts(NS, None).unwrap();
        for bytes in [disk, file] {
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("Troublemakers") && !text.contains("categor") && !text.contains(&id.to_string()));
        }
    }

    #[test]
    fn the_account_file_brings_them_back() {
        let store = signed_in();
        let family = add_category(NS, "Family").unwrap();
        set_in_category(NS, AMINA, family, true).unwrap();
        let file = host::account_file(NS).unwrap();
        host::delete_identity(NS, "pw").unwrap();
        drop(store);

        let _new_phone = crate::dm_event_handler::tests::isolated_store("another");
        host::open_copy(NS, host::CopySource::File(file.clone()), "pw").unwrap();
        assert_eq!(of(AMINA), ["Family"]);
        assert!(of(RAVI).is_empty());
    }

    #[test]
    fn the_same_name_with_another_number_is_the_same_category() {
        let category = |id, name: &str| Category { id, name: name.into() };
        let here = [category(1, "Family"), category(2, "Renamed")];
        let copied = [category(7, "family"), category(2, "Work"), category(9, "New")];
        let mut contacts = [SavedContact { categories: vec![7, 2, 9], ..SavedContact::unknown(AMINA.into()) }];
        crate::categories::use_numbers_of(&here, &copied, &mut contacts);
        assert_eq!(contacts[0].categories, [1, 2, 9]);
    }
}
