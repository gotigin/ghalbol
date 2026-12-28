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

/// The contacts of the open account, locked with `password`, or readable for anybody without one.
/// Also returns how many there are.
pub fn export_contacts(app_namespace: &str, password: Option<&str>) -> Result<(Vec<u8>, usize), String> {
    let me = unlocked_identity_clone()?;
    let people = file::people(contacts_v1::list_contacts(app_namespace).map_err(|e| e.to_string())?);
    let n = people.len();
    let made = match password {
        Some(password) => {
            super::identity::require_app_password(password)?;
            file::write(&me, &people, password)?
        }
        None => file::write_plain(people)?,
    };
    Ok((made, n))
}

/// The name offered when the file is saved.
pub fn contacts_file_name(locked: bool) -> String {
    let ending = if locked { "ghalbol" } else { "json" };
    format!("GhalBol contacts {}.{ending}", chrono::Local::now().format("%Y-%m-%d"))
}

/// An error for a chosen file that holds no contacts, whatever password somebody has.
pub fn check_contacts_file(bytes: &[u8]) -> Result<(), String> {
    file::check(bytes)
}

/// Whether [`import_contacts`] needs something typed: not for a plain file, nor for one that the open
/// account made.
pub fn contacts_file_needs_password(bytes: &[u8]) -> bool {
    file::is_locked(bytes) && !unlocked_identity_clone().is_ok_and(|me| file::open_as_owner(bytes, &me).is_some())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportedContacts {
    pub added: usize,
    pub already_here: usize,
    /// These people probably don't know this account. A plain file doesn't say where it comes from:
    /// there it is so when somebody was added.
    pub new_to_them: bool,
}

/// Add the people of a contacts file. `typed` is its password, or the private key of the account
/// that made it; a plain file needs none. Who is here already keeps name and chat; a block here or in the file counts.
pub fn import_contacts(app_namespace: &str, bytes: &[u8], typed: &str) -> Result<ImportedContacts, String> {
    let me = unlocked_identity_clone()?;
    let locked = file::is_locked(bytes);
    let own = file::open_as_owner(bytes, &me);
    let from_other_account = locked && own.is_none();
    let mut people = match own {
        Some(people) => people,
        None if locked => file::open(bytes, typed),
        None => file::read_plain(bytes),
    }?;
    let my_key = me.identity_wire();
    people.retain(|c| !same_contact_pk(&my_key, &c.public_key_hex));
    // What is under way with them ends.
    let blocked: Vec<String> = people
        .iter()
        .filter(|c| c.is_blocked && !contacts_v1::is_blocked(app_namespace, &c.public_key_hex))
        .map(|c| c.public_key_hex.clone())
        .collect();
    let all = people.len();
    let added = contacts_v1::add_people(app_namespace, people).map_err(|e| e.to_string())?;
    for key in &blocked {
        super::contacts::end_with_blocked(key);
    }
    let without_preview: Vec<&str> =
        added.iter().filter(|c| c.last_message_at_ms.is_none()).map(|c| c.public_key_hex.as_str()).collect();
    crate::dm_event_handler::restore_previews(app_namespace, &without_preview);
    p2p_runtime::p2p_register_dm_peers(
        added.iter().filter(|c| !c.is_blocked).map(|c| c.public_key_hex.clone()).collect(),
    );
    let new_to_them = from_other_account || (!locked && !added.is_empty());
    Ok(ImportedContacts { added: added.len(), already_here: all - added.len(), new_to_them })
}
