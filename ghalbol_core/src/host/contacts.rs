//! Contacts, roster, invites, and availability.


use crate::contacts_v1::{self, SavedContact};

use super::short_key;
use crate::p2p_runtime;
use crate::public_key_util::same_contact_pk;

#[derive(Clone, Debug)]
pub struct RosterEntry {
    pub public_key_hex: String,
    pub title: String,
    pub preview: String,
    pub unread: u32,
    pub is_known: bool,
    pub is_blocked: bool,
    pub availability: String,
    /// "Hide my address" for this contact.
    pub hide_address: bool,
    /// They wrote last and wait for an answer.
    pub your_turn: bool,
    /// New messages from them show no notice.
    pub muted: bool,
    /// Their account was blocked for good, by whoever holds its key ([`crate::account_block`]).
    pub account_blocked: bool,
    /// Numbers of the person's own categories it is in ([`categories`](super::categories)).
    pub categories: Vec<u32>,
}

/// What someone reads who opens, scans or pastes the invitation they made themselves.
pub const OWN_INVITATION: &str =
    "This is your own invitation. Send it to the person you want to talk to.";

/// English of `account_blocked_own`.
pub const OWN_ACCOUNT_BLOCKED: &str = "This account is blocked for good.";

fn own_key() -> Option<String> {
    crate::session_runtime::unlocked_identity_clone().ok().map(|me| me.identity_wire())
}

/// Whether `public_key_hex` is the unlocked identity itself.
pub fn is_own_key(public_key_hex: &str) -> bool {
    own_key().is_some_and(|me| same_contact_pk(&me, public_key_hex))
}

/// Every saved contact. An own entry, which earlier versions let people add, shows only when it
/// holds messages; the ⋮ menu of that chat can remove it.
pub fn list_roster(app_namespace: &str) -> Result<Vec<RosterEntry>, String> {
    let list = contacts_v1::list_contacts(app_namespace).map_err(|e| e.to_string())?;
    let me = own_key();
    Ok(list
        .into_iter()
        .filter(|c| c.has_public_key())
        .filter(|c| {
            c.last_message_at_ms.is_some()
                || !me.as_ref().is_some_and(|me| same_contact_pk(me, &c.public_key_hex))
        })
        .map(|c| roster_entry(app_namespace, c))
        .collect())
}

pub fn add_contact(
    app_namespace: &str,
    public_key_hex: &str,
    alias: Option<&str>,
) -> Result<(), String> {
    let pk = super::require_contact_pk(public_key_hex)?;
    if is_own_key(&pk) {
        return Err(OWN_INVITATION.into());
    }
    refuse_blocked(app_namespace, &pk)?;
    let contact = SavedContact {
        public_key_hex: pk,
        display_alias: alias.map(str::to_string),
        availability_status: None,
        last_message_preview: None,
        last_message_at_ms: None,
        unread_count: 0,
        created_at_ms: None,
        updated_at_ms: None,
        is_known: true,
        is_blocked: false,
        chat_room_exit_at_ms: None,
        hide_address: false,
        your_turn: false,
        muted_until_ms: None,
        categories: Vec::new(),
        imported: false,
    };
    let saved = contacts_v1::upsert_contact(app_namespace, contact).map_err(|e| e.to_string())?;
    if saved.last_message_at_ms.is_none() {
        crate::dm_event_handler::restore_preview(app_namespace, &saved.public_key_hex, false);
    }
    let _ = p2p_runtime::p2p_register_dm_peer(&saved.public_key_hex);
    Ok(())
}

/// The last message of this contact needs no answer.
pub fn no_reply_needed(app_namespace: &str, public_key_hex: &str) -> Result<(), String> {
    contacts_v1::set_your_turn(app_namespace, public_key_hex, false).map_err(|e| e.to_string())
}

/// Rename (or clear) a contact's display alias. Empty alias clears the name.
pub fn rename_contact(
    app_namespace: &str,
    public_key_hex: &str,
    alias: &str,
) -> Result<(), String> {
    let pk = public_key_hex.trim();
    if !contacts_v1::is_valid_public_key_hex(pk) {
        return Err("public key is not valid".into());
    }
    let contact = SavedContact {
        public_key_hex: pk.to_string(),
        display_alias: Some(alias.to_string()),
        availability_status: None,
        last_message_preview: None,
        last_message_at_ms: None,
        unread_count: 0,
        created_at_ms: None,
        updated_at_ms: None,
        is_known: true,
        is_blocked: false,
        chat_room_exit_at_ms: None,
        hide_address: false,
        your_turn: false,
        muted_until_ms: None,
        categories: Vec::new(),
        imported: false,
    };
    let _ = contacts_v1::upsert_contact(app_namespace, contact).map_err(|e| e.to_string())?;
    Ok(())
}

/// Adding, calling or writing to somebody never lifts a block; only [`set_blocked`] does.
fn refuse_blocked(app_namespace: &str, public_key_hex: &str) -> Result<(), String> {
    if contacts_v1::is_blocked(app_namespace, public_key_hex) {
        return Err("Blocked".into());
    }
    Ok(())
}

pub fn mark_known(app_namespace: &str, public_key_hex: &str) -> Result<(), String> {
    let pk = super::require_contact_pk(public_key_hex)?;
    refuse_blocked(app_namespace, &pk)?;
    contacts_v1::set_contact_trust(app_namespace, &pk, Some(true), None)
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn remove_contact(app_namespace: &str, public_key_hex: &str) -> Result<(), String> {
    let pk = public_key_hex.trim();
    if !contacts_v1::is_valid_public_key_hex(pk) {
        return Err("public key is not valid".into());
    }
    let contact = contacts_v1::SavedContact {
        public_key_hex: pk.to_string(),
        display_alias: None,
        availability_status: None,
        last_message_preview: None,
        last_message_at_ms: None,
        unread_count: 0,
        created_at_ms: None,
        updated_at_ms: None,
        is_known: false,
        is_blocked: false,
        chat_room_exit_at_ms: None,
        hide_address: false,
        your_turn: false,
        muted_until_ms: None,
        categories: Vec::new(),
        imported: false,
    };
    contacts_v1::remove_contact(app_namespace, &contact).map_err(|e| e.to_string())
}

/// Block or unblock. A call with somebody who gets blocked ends at once, and the connection to them
/// is closed a moment later, after it has carried the end of the call.
pub fn set_blocked(app_namespace: &str, public_key_hex: &str, blocked: bool) -> Result<(), String> {
    let pk = super::require_contact_pk(public_key_hex)?;
    contacts_v1::set_contact_trust(app_namespace, &pk, None, Some(blocked))
        .map_err(|e| e.to_string())?;
    if blocked {
        end_with_blocked(&pk);
    } else {
        crate::file_transfer::blocked(&pk, false);
    }
    Ok(())
}

/// End what is under way with somebody who was just blocked.
pub(crate) fn end_with_blocked(public_key_hex: &str) {
    crate::file_transfer::blocked(public_key_hex, true);
    super::calls::end_call_with(public_key_hex);
}

/// "Hide my address" for one contact: calls with them go through the bridge.
pub fn set_contact_hide_address(
    app_namespace: &str,
    public_key_hex: &str,
    hide: bool,
) -> Result<(), String> {
    let pk = super::require_contact_pk(public_key_hex)?;
    contacts_v1::set_contact_hide_address(app_namespace, &pk, hide).map_err(|e| e.to_string())
}

/// How long the messages of one contact show no notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mute {
    EightHours,
    Week,
    Always,
    Off,
}

/// Mute the messages of one contact on this device. They still arrive and count as unread, and
/// calls still ring. The contact is not told.
pub fn set_muted(app_namespace: &str, public_key_hex: &str, mute: Mute) -> Result<(), String> {
    const HOUR_MS: i64 = 60 * 60 * 1000;
    let pk = super::require_contact_pk(public_key_hex)?;
    let until = match mute {
        Mute::EightHours => Some(contacts_v1::now_ms() + 8 * HOUR_MS),
        Mute::Week => Some(contacts_v1::now_ms() + 7 * 24 * HOUR_MS),
        Mute::Always => Some(i64::MAX),
        Mute::Off => None,
    };
    contacts_v1::set_contact_muted(app_namespace, &pk, until).map_err(|e| e.to_string())?;
    if until.is_some() {
        crate::message_notify::clear_for_peer(&pk);
    }
    Ok(())
}

/// The name that the own invitation carries: the display name, if there is one and the person has
/// not taken it out ([`set_name_in_invitation`]).
pub fn name_in_invitation(app_namespace: &str) -> Option<String> {
    let name = super::local_display_name(app_namespace);
    let without = crate::preferences_v1::invite_without_name_get(&super::cfg(app_namespace)).unwrap_or(true);
    (!name.is_empty() && !without).then_some(name)
}

pub fn set_name_in_invitation(app_namespace: &str, with: bool) -> Result<(), String> {
    crate::preferences_v1::invite_without_name_set(&super::cfg(app_namespace), !with).map_err(|e| e.to_string())
}

/// The invitation of `identity_wire`. A bare key without its algorithm counts as secp256k1.
pub fn invite_links(identity_wire: &str, alias: Option<&str>) -> Result<(String, String), String> {
    let map = crate::connect_invite_v1::build_connect_invite_wire_map(
        crate::p2p::DEFAULT_GOSSIP_TOPIC,
        identity_wire,
        alias,
    )?;
    let https = crate::connect_invite_v1::connect_invite_https_uri_from_wire_map(&map)?;
    let app = crate::connect_invite_v1::connect_invite_app_uri_from_wire_map(&map)?;
    Ok((https, app))
}

/// What **Share invitation** sends next to the picture, in the language of the app: a greeting, with
/// `name` if there is one, what GhalBol is, and the link on a line of its own.
pub fn invitation_message(link: &str, name: Option<&str>) -> String {
    let hello = match name {
        Some(name) => crate::i18n::tfc("invite_hello_name", &[("name", name)]),
        None => crate::i18n::tc("invite_hello"),
    };
    format!("{hello}\n{}\n{link}", crate::i18n::tc("invite_words"))
}

/// Who an invitation link, or a message with one in it, is for: identity and the name the link gives, if any. Adds nobody.
pub fn invite_preview(raw: &str) -> Result<(String, Option<String>), String> {
    let value = crate::connect_invite_v1::parse_invite_in_text(raw.trim())?;
    let wire = crate::connect_invite_v1::identity_wire_from_invite(&value)?;
    Ok((wire, crate::connect_invite_v1::global_alias_from_invite(&value)))
}

/// Add the contact an invitation link is for, and return their key.
///
/// A contact's bare key works too, for people who exchange keys themselves.
pub fn accept_invite(app_namespace: &str, raw: &str) -> Result<String, String> {
    if let Ok(key) = super::require_contact_pk(raw.trim()) {
        add_contact(app_namespace, &key, None)?;
        return Ok(key);
    }
    let (wire, alias) = invite_preview(raw)?;
    // Whoever made the link chose the name in it. It never replaces one that this person gave.
    let alias = alias.filter(|_| !has_given_name(app_namespace, &wire));
    add_contact(app_namespace, &wire, alias.as_deref())?;
    Ok(wire)
}

fn has_given_name(app_namespace: &str, public_key_hex: &str) -> bool {
    contacts_v1::list_contacts(app_namespace).unwrap_or_default().iter().any(|c| {
        c.public_key_hex.eq_ignore_ascii_case(public_key_hex)
            && c.is_known
            && c.display_alias.as_deref().is_some_and(|name| !name.trim().is_empty())
    })
}

/// The algorithm of a contact's public key, as it stands before the key (none there: secp256k1).
pub fn key_algorithm(public_key_hex: &str) -> Result<&'static str, String> {
    crate::identity::Identity::parse(public_key_hex).map(|id| id.algorithm.wire_id())
}

pub fn availability_status() -> String {
    p2p_runtime::p2p_get_availability_status()
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

pub fn set_availability_status(status: &str) -> Result<(), String> {
    let v = p2p_runtime::p2p_set_availability_status(status);
    if v.get("ok").and_then(|x| x.as_bool()) == Some(false) {
        return Err(v
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("could not save status")
            .to_string());
    }
    Ok(())
}

pub fn clear_unread(app_namespace: &str, public_key_hex: &str) {
    let _ = contacts_v1::clear_unread(app_namespace, public_key_hex);
}

/// While somebody else may hold the device: the only person that may be named.
static NAME_ONLY: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Until this is called with `None`, notices and calls name only `peer`, and the notices of other
/// people that are on screen go away.
pub fn name_only(peer: Option<&str>) {
    *NAME_ONLY.lock().unwrap_or_else(|e| e.into_inner()) = peer.map(str::to_string);
    if peer.is_some() {
        crate::message_notify::take_replies();
        if let Some(ns) = crate::dm_event_handler::active_app_namespace() {
            super::hold_next_window(&ns);
        }
    }
    let (Some(peer), Some(ns)) = (peer, crate::dm_event_handler::active_app_namespace()) else {
        return;
    };
    for contact in contacts_v1::list_contacts(&ns).unwrap_or_default() {
        if !contact.public_key_hex.eq_ignore_ascii_case(peer) {
            crate::message_notify::clear_for_peer(&contact.public_key_hex);
        }
    }
}

/// Somebody else may hold the device ([`name_only`]), also after its window was closed.
pub fn names_only_one() -> bool {
    NAME_ONLY.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Contact alias, else a short key — call banner and message notifications.
pub(crate) fn peer_display_name(peer_pk_hex: &str) -> String {
    let pk = peer_pk_hex.trim();
    if pk.is_empty() {
        return String::new();
    }
    let only = NAME_ONLY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if only.is_some_and(|only| !only.eq_ignore_ascii_case(pk)) {
        return "GhalBol".into();
    }
    if let Some(ns) = crate::dm_event_handler::active_app_namespace() {
        if let Ok(Some(c)) = contacts_v1::find_by_public_key(&ns, pk) {
            if let Some(alias) = c
                .display_alias
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                // Notification summaries / call banners must not carry unbounded aliases.
                return alias.chars().take(128).collect();
            }
        }
    }
    short_key(pk)
}

fn roster_entry(app_namespace: &str, c: SavedContact) -> RosterEntry {
    let title = c
        .display_alias
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| short_key(&c.public_key_hex));
    let muted = c.is_muted();
    let account_blocked = crate::account_block::blocked_since(app_namespace, &c.public_key_hex).is_some();
    let preview = c
        .last_message_preview
        .unwrap_or_default()
        .trim()
        .to_string();
    RosterEntry {
        public_key_hex: c.public_key_hex,
        title,
        preview,
        unread: c.unread_count,
        is_known: c.is_known,
        is_blocked: c.is_blocked,
        // Whoever blocked the account isn't there any more, whatever they said last.
        availability: c.availability_status.filter(|_| !account_blocked).unwrap_or_default(),
        hide_address: c.hide_address,
        your_turn: c.your_turn && !account_blocked,
        muted,
        account_blocked,
        categories: c.categories,
    }
}

/// Before we call somebody. Fails if they are blocked, or the open account is.
pub(crate) fn may_reach(peer_public_key_hex: &str) -> Result<(), String> {
    match crate::dm_event_handler::active_app_namespace() {
        Some(ns) if crate::account_block::own_block(&ns).is_some() => Err(OWN_ACCOUNT_BLOCKED.into()),
        Some(ns) => refuse_blocked(&ns, peer_public_key_hex),
        None => Ok(()),
    }
}

/// Before we write to somebody: they become a known contact. Fails if they are blocked.
pub(crate) fn note_outbound_trust(peer_public_key_hex: &str) -> Result<(), String> {
    may_reach(peer_public_key_hex)?;
    if let Some(ns) = crate::dm_event_handler::active_app_namespace() {
        let _ = mark_known(&ns, peer_public_key_hex);
    }
    Ok(())
}

