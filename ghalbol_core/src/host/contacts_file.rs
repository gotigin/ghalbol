//! Contacts taken from one account to another, in a file that the person keeps.

use crate::contacts_file as file;
use crate::contacts_v1;
use crate::p2p_runtime;
use crate::public_key_util::same_contact_pk;
use crate::session_runtime::unlocked_identity_clone;

pub use crate::contacts_file::MAX_BYTES as MAX_CONTACTS_FILE_BYTES;

/// How many people a contacts file of this account would hold.
pub fn contacts_to_export(app_namespace: &str) -> usize {
    file::people(contacts_v1::list_contacts(app_namespace).unwrap_or_default()).len()
}

/// The contacts of the open account, locked with `password`. Also returns how many there are.
pub fn export_contacts(app_namespace: &str, password: &str) -> Result<(Vec<u8>, usize), String> {
    super::identity::require_app_password(password)?;
    let people = file::people(contacts_v1::list_contacts(app_namespace).map_err(|e| e.to_string())?);
    Ok((file::write(&unlocked_identity_clone()?, &people, password)?, people.len()))
}

/// The name offered when the file is saved.
pub fn contacts_file_name() -> String {
    format!("GhalBol contacts {}.ghalbol", chrono::Local::now().format("%Y-%m-%d"))
}

/// An error for a chosen file that no password could open.
pub fn check_contacts_file(bytes: &[u8]) -> Result<(), String> {
    file::check(bytes)
}

/// Whether the open account made this file. It needs no password then.
pub fn is_own_contacts_file(bytes: &[u8]) -> bool {
    unlocked_identity_clone().is_ok_and(|me| file::open_as_owner(bytes, &me).is_some())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportedContacts {
    pub added: usize,
    pub already_here: usize,
    /// The file comes from another account, so these people don't know this one.
    pub from_other_account: bool,
}

/// Add the people of a contacts file. `typed` is its password, or the recovery code of the account
/// that made it. Who is here already keeps name and chat; a block here or in the file counts.
pub fn import_contacts(app_namespace: &str, bytes: &[u8], typed: &str) -> Result<ImportedContacts, String> {
    let me = unlocked_identity_clone()?;
    let own = file::open_as_owner(bytes, &me);
    let from_other_account = own.is_none();
    let mut people = own.unwrap_or_else(|| file::open(bytes, typed))?;
    let my_key = me.identity_wire();
    people.retain(|c| !same_contact_pk(&my_key, &c.public_key_hex));
    let blocked: Vec<String> = people
        .iter()
        .filter(|c| c.is_blocked && !contacts_v1::is_blocked(app_namespace, &c.public_key_hex))
        .map(|c| c.public_key_hex.clone())
        .collect();
    let all = people.len();
    let added = contacts_v1::add_people(app_namespace, people).map_err(|e| e.to_string())?;
    for key in &blocked {
        // Also ends what is under way with them.
        super::set_blocked(app_namespace, key, true)?;
    }
    for contact in &added {
        if contact.last_message_at_ms.is_none() {
            crate::dm_event_handler::restore_preview(app_namespace, &contact.public_key_hex, false);
        }
        if !contact.is_blocked {
            let _ = p2p_runtime::p2p_register_dm_peer(&contact.public_key_hex);
        }
    }
    Ok(ImportedContacts { added: added.len(), already_here: all - added.len(), from_other_account })
}
