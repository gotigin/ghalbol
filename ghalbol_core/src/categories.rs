//! The person's own categories of contacts, such as "Family" or "Work", to keep them in order. A
//! contact can be in none, one or several. Nobody else learns of them: they are sent to no one and
//! stay out of contacts files. `docs/DESIGN.md` § Categories.
//!
//! The names are in the sealed part of the preferences; each contact holds the numbers of its own
//! ([`SavedContact::categories`]), so a new name changes no contact.

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};

use crate::contacts_v1::SavedContact;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    /// Drawn at random: two devices of one account must not give the same one to different names.
    pub id: u32,
    pub name: String,
}

impl Category {
    /// A number that none of `all` has.
    pub(crate) fn new(name: String, all: &[Self]) -> Self {
        loop {
            let id = OsRng.next_u32();
            if all.iter().all(|c| c.id != id) {
                return Self { id, name };
            }
        }
    }

    /// Small and capital letters make no difference.
    pub(crate) fn is_called(&self, name: &str) -> bool {
        self.name.to_lowercase() == name.to_lowercase()
    }
}

/// `contacts` come from a copy with the categories `copied`. One that is here under the same name
/// with another number is the same category.
pub(crate) fn use_numbers_of(here: &[Category], copied: &[Category], contacts: &mut [SavedContact]) {
    for old in copied.iter().filter(|c| here.iter().all(|h| h.id != c.id)) {
        let Some(new) = here.iter().find(|h| h.is_called(&old.name)) else {
            continue;
        };
        for contact in contacts.iter_mut() {
            contact.categories.iter_mut().filter(|id| **id == old.id).for_each(|id| *id = new.id);
        }
    }
}
