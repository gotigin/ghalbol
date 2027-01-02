//! App-level preferences stored next to the keystore under the same [`StorageConfig`]. Names and
//! status are sealed inside the file ([`crate::local_store`]); the rest is readable before unlock.
//!
//! v1 file: **`{namespace_data_dir}/preferences_v1.json`** (see [`crate::storage::namespace_data_dir`]).

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::DecryptedIdentity;
use crate::categories::Category;
use crate::local_store::{self, StoreKey};
use crate::storage::{KeystoreStorageError, StorageConfig};

const PREFERENCES_FORMAT_VERSION: u64 = 1;
/// Soft ceiling — preferences are tiny; a runaway file must not map into RAM.
const MAX_PREFERENCES_JSON_BYTES: u64 = 1024 * 1024;
const MAX_COORD_BASE_URL_CHARS: usize = 2048;
const MAX_PEER_ALIAS_ENTRIES: usize = 4096;

static IO_CHAIN: OnceLock<Mutex<()>> = OnceLock::new();

fn io_chain() -> &'static Mutex<()> {
    IO_CHAIN.get_or_init(|| Mutex::new(()))
}

fn with_prefs_io<T>(
    f: impl FnOnce() -> Result<T, KeystoreStorageError>,
) -> Result<T, KeystoreStorageError> {
    let _guard = io_chain()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    f()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreferencesV1 {
    pub format_version: u64,
    /// [`PrivatePreferences`], sealed. The rest is needed before unlock, so it stays readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_private: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub peer_display_aliases: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_status: Option<String>,
    #[serde(default)]
    pub coord_base_url: Option<String>,
    #[serde(default)]
    pub coord_insecure_tls: bool,
    #[serde(default)]
    pub ui_locale: Option<String>,
    /// The salt of a lock with a changed password, until the person was told that it is changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) untold_lock: Option<String>,
    /// Optional name embedded in invitations (`global_alias`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_display_name: Option<String>,
    /// All calls go through the bridge ([`crate::address_privacy`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_address: bool,
    /// Chat list beside an open room, in layout pixels. `None`: the app decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_list_width: Option<f64>,
    /// How far the person was told that the phone stops the app ([`crate::background`]).
    #[serde(skip)]
    background_told: u8,
    /// The own invitation leaves out `local_display_name`.
    #[serde(skip)]
    invite_without_name: bool,
    /// The steps of a dial are not spoken ([`crate::call_voice`]).
    #[serde(skip)]
    calls_without_voice: bool,
    /// The version that the person put aside ([`crate::update_check`]).
    #[serde(skip)]
    update_aside: String,
    /// The person's own categories of contacts ([`crate::categories`]).
    #[serde(skip)]
    categories: Vec<Category>,
    /// New versions are not downloaded before a tap ([`crate::self_update`]).
    #[serde(skip)]
    updates_by_hand: bool,
    /// Sealed from the start, so there is never a readable one.
    #[serde(skip)]
    copies: CopySettings,
    /// The file or its sealed part does not open, so `hide_address` may be missing.
    #[serde(skip)]
    unreadable: bool,
}

const PRIVATE_LABEL: &str = "preferences";

/// What only the person should see. Unencrypted at the top level of the file in earlier versions.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct PrivatePreferences {
    #[serde(default)]
    peer_display_aliases: HashMap<String, String>,
    #[serde(default)]
    availability_status: Option<String>,
    #[serde(default)]
    local_display_name: Option<String>,
    #[serde(default)]
    hide_address: bool,
    #[serde(default)]
    chat_list_width: Option<f64>,
    #[serde(default)]
    copies: CopySettings,
    #[serde(default)]
    background_told: u8,
    #[serde(default)]
    invite_without_name: bool,
    #[serde(default)]
    calls_without_voice: bool,
    #[serde(default)]
    update_aside: String,
    #[serde(default)]
    categories: Vec<Category>,
    #[serde(default)]
    updates_by_hand: bool,
}

/// Which copies of the account the person keeps ([`crate::account_copy`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CopySettings {
    /// A copy in the Google backup of this phone.
    pub google: bool,
    /// Messages are in the copies too.
    pub messages: bool,
    /// When an account file was saved last.
    pub file_at_ms: Option<i64>,
    /// The account is new on this device, and the person has not yet chosen or passed its copies.
    pub copies_due: bool,
}

impl Default for CopySettings {
    /// No copy until the person chooses one; messages are in it unless they take them out.
    fn default() -> Self {
        Self { google: false, messages: true, file_at_ms: None, copies_due: false }
    }
}

fn open_sealed(sealed: &str, key: &StoreKey) -> Option<PrivatePreferences> {
    let json = key.open(PRIVATE_LABEL, B64.decode(sealed).ok()?).ok()?;
    serde_json::from_slice(&json).ok()
}

/// The person's own name in the preferences `file` of an identity that is not signed in.
pub(crate) fn display_name_in(file: &Path, ident: &crate::DecryptedIdentity) -> Option<String> {
    let prefs = parse_preferences_json(&read_preferences_utf8_capped(file).ok()??).ok()?;
    let sealed = || open_sealed(prefs.sealed_private.as_deref()?, &StoreKey::from_identity(ident));
    prefs.local_display_name.clone().or_else(|| sanitize_peer_display_alias(&sealed()?.local_display_name?))
}

/// The same in the settings of a copy ([`export_for_copy`]).
pub(crate) fn display_name_in_copy(copied: &serde_json::Value) -> Option<String> {
    let copied = CopiedPreferences::deserialize(copied).ok()?;
    sanitize_peer_display_alias(&copied.private.local_display_name?)
}

impl PreferencesV1 {
    fn has_plain_private(&self) -> bool {
        !self.peer_display_aliases.is_empty()
            || self.availability_status.is_some()
            || self.local_display_name.is_some()
            || self.hide_address
            || self.chat_list_width.is_some()
    }

    /// Hidden unless we know that it is not.
    fn hides_address(&self) -> bool {
        self.hide_address || self.unreadable
    }

    /// Fill in the private part. Without the key (logged out, or sealed by another identity) it
    /// stays empty. Values still unencrypted are newer than sealed ones and win.
    fn open_private(&mut self) {
        let Some(sealed) = self.sealed_private.as_deref() else {
            return;
        };
        let Some(private) = local_store::current_key().ok().and_then(|key| open_sealed(sealed, &key)) else {
            self.unreadable = true;
            return;
        };
        self.take_missing(private);
    }

    fn take_missing(&mut self, private: PrivatePreferences) {
        self.hide_address |= private.hide_address;
        if self.copies == CopySettings::default() {
            self.copies = private.copies;
        }
        for (k, v) in private.peer_display_aliases {
            self.peer_display_aliases.entry(k).or_insert(v);
        }
        self.availability_status = self.availability_status.take().or(private.availability_status);
        self.local_display_name = self.local_display_name.take().or(private.local_display_name);
        self.chat_list_width = self.chat_list_width.or(private.chat_list_width);
        self.background_told = self.background_told.max(private.background_told);
        self.invite_without_name |= private.invite_without_name;
        self.calls_without_voice |= private.calls_without_voice;
        self.updates_by_hand |= private.updates_by_hand;
        if self.update_aside.is_empty() {
            self.update_aside = private.update_aside;
        }
        for category in private.categories {
            if !self.categories.iter().any(|c| c.id == category.id || c.is_called(&category.name)) {
                self.categories.push(category);
            }
        }
    }

    fn private(&self) -> PrivatePreferences {
        PrivatePreferences {
            peer_display_aliases: self.peer_display_aliases.clone(),
            availability_status: self.availability_status.clone(),
            local_display_name: self.local_display_name.clone(),
            hide_address: self.hides_address(),
            chat_list_width: self.chat_list_width,
            copies: self.copies,
            background_told: self.background_told,
            invite_without_name: self.invite_without_name,
            calls_without_voice: self.calls_without_voice,
            updates_by_hand: self.updates_by_hand,
            update_aside: self.update_aside.clone(),
            categories: self.categories.clone(),
        }
    }

    /// The form that goes to disk.
    fn sealed(&self, key: &StoreKey) -> io::Result<Self> {
        let private = self.private();
        let sealed_private = if private == PrivatePreferences::default() {
            None
        } else {
            let json = serde_json::to_vec(&private).map_err(io::Error::other)?;
            Some(B64.encode(key.seal(PRIVATE_LABEL, &json)?))
        };
        Ok(Self {
            sealed_private,
            coord_base_url: self.coord_base_url.clone(),
            coord_insecure_tls: self.coord_insecure_tls,
            ui_locale: self.ui_locale.clone(),
            untold_lock: self.untold_lock.clone(),
            ..Self::default()
        })
    }
}

/// Encrypt the private part of a file written by an earlier version.
pub(crate) fn seal_private_preferences(
    cfg: &StorageConfig,
    own_public_key: Option<&str>,
) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        if read_preferences(cfg)?.has_plain_private() {
            let mut prefs = load_preferences_v1(cfg)?;
            // The Flutter version kept the person's own name under their public key.
            if prefs.local_display_name.is_none() {
                prefs.local_display_name = own_public_key
                    .and_then(|key| prefs.peer_display_aliases.remove(&key.to_lowercase()));
            }
            save_preferences_v1(cfg, &prefs)?;
        }
        Ok(())
    })
}

impl Default for PreferencesV1 {
    fn default() -> Self {
        Self {
            format_version: PREFERENCES_FORMAT_VERSION,
            sealed_private: None,
            peer_display_aliases: HashMap::new(),
            availability_status: None,
            coord_base_url: None,
            coord_insecure_tls: false,
            ui_locale: None,
            untold_lock: None,
            local_display_name: None,
            hide_address: false,
            chat_list_width: None,
            background_told: 0,
            invite_without_name: false,
            calls_without_voice: false,
            updates_by_hand: false,
            update_aside: String::new(),
            categories: Vec::new(),
            copies: CopySettings::default(),
            unreadable: false,
        }
    }
}

pub fn preferences_v1_path(cfg: &StorageConfig) -> Result<PathBuf, KeystoreStorageError> {
    let mut p = crate::storage::namespace_data_dir(cfg)?;
    p.push("preferences_v1.json");
    Ok(p)
}

fn prefs_file_modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn read_preferences_utf8_capped(path: &Path) -> Result<Option<String>, KeystoreStorageError> {
    if !path.exists() {
        return Ok(None);
    }
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() > MAX_PREFERENCES_JSON_BYTES {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "preferences_v1.json exceeds size limit",
        )));
    }
    let bytes = fs::read(path)?;
    Ok(String::from_utf8(bytes).ok())
}

fn adopt_preferences_tmp(main: &Path, tmp: &Path) {
    let _ = fs::rename(tmp, main);
}

fn sanitize_loaded_preferences(mut p: PreferencesV1) -> Result<PreferencesV1, KeystoreStorageError> {
    if p.format_version != PREFERENCES_FORMAT_VERSION {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported preferences format_version",
        )));
    }
    let mut aliases = HashMap::new();
    for (k, v) in p.peer_display_aliases.drain() {
        if aliases.len() >= MAX_PEER_ALIAS_ENTRIES {
            break;
        }
        let key = k.trim().to_lowercase();
        // Identity wires are short; refuse pathological map keys from a hand-edited prefs file.
        if key.is_empty() || key.len() > 192 {
            continue;
        }
        if let Some(alias) = sanitize_peer_display_alias(&v) {
            aliases.insert(key, alias);
        }
    }
    p.peer_display_aliases = aliases;
    if let Some(url) = p.coord_base_url.as_mut() {
        let t = url.trim().trim_end_matches('/').to_string();
        if t.is_empty() || t.chars().count() > MAX_COORD_BASE_URL_CHARS {
            p.coord_base_url = None;
        } else {
            *url = t;
        }
    }
    if let Some(status) = p.availability_status.take() {
        p.availability_status = sanitize_peer_display_alias(&status);
    }
    if let Some(name) = p.local_display_name.take() {
        p.local_display_name = sanitize_peer_display_alias(&name);
    }
    if let Some(locale) = p.ui_locale.as_mut() {
        let t = locale.trim().to_string();
        if t.is_empty() || t.len() > 32 {
            p.ui_locale = None;
        } else {
            *locale = t;
        }
    }
    Ok(p)
}

fn parse_preferences_json(s: &str) -> Result<PreferencesV1, KeystoreStorageError> {
    let p: PreferencesV1 = serde_json::from_str(s).map_err(|e| {
        io::Error::new(io::ErrorKind::InvalidData, format!("preferences json: {e}"))
    })?;
    sanitize_loaded_preferences(p)
}

fn load_preferences_v1(cfg: &StorageConfig) -> Result<PreferencesV1, KeystoreStorageError> {
    let mut prefs = read_preferences(cfg)?;
    prefs.open_private();
    Ok(prefs)
}

/// The file as it is, with the private part still sealed.
fn read_preferences(cfg: &StorageConfig) -> Result<PreferencesV1, KeystoreStorageError> {
    let path = preferences_v1_path(cfg)?;
    let tmp_path = path.with_extension("json.tmp");
    let main_s = read_preferences_utf8_capped(&path)?;
    let tmp_s = read_preferences_utf8_capped(&tmp_path)?;

    if main_s.is_none() && tmp_s.is_none() {
        return Ok(PreferencesV1 {
            unreadable: path.exists() || tmp_path.exists(),
            ..PreferencesV1::default()
        });
    }

    let main_p = main_s.as_deref().and_then(|s| parse_preferences_json(s).ok());
    let tmp_p = tmp_s.as_deref().and_then(|s| parse_preferences_json(s).ok());

    let prefer_tmp = match (&main_p, &tmp_p) {
        (None, Some(_)) => true,
        (Some(_), None) => false,
        (Some(_), Some(_)) => matches!(
            (prefs_file_modified(&path), prefs_file_modified(&tmp_path)),
            (Some(m), Some(t)) if t >= m
        ),
        (None, None) => false,
    };

    if prefer_tmp {
        if let Some(p) = tmp_p {
            adopt_preferences_tmp(&path, &tmp_path);
            return Ok(p);
        }
    }

    if let Some(p) = main_p {
        if tmp_path.exists() && (tmp_p.is_none() || !prefer_tmp) {
            let _ = fs::remove_file(&tmp_path);
        }
        return Ok(p);
    }

    if let Some(p) = tmp_p {
        adopt_preferences_tmp(&path, &tmp_path);
        return Ok(p);
    }

    if let Some(s) = main_s {
        return parse_preferences_json(&s);
    }
    if let Some(s) = tmp_s {
        return parse_preferences_json(&s);
    }
    Ok(PreferencesV1::default())
}

fn save_preferences_v1(
    cfg: &StorageConfig,
    prefs: &PreferencesV1,
) -> Result<(), KeystoreStorageError> {
    let path = preferences_v1_path(cfg)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    use std::io::Write;
    // Logged out, only settings outside the private part can have changed: keep it as it was read.
    let on_disk = match local_store::current_key() {
        Ok(key) => prefs.sealed(&key)?,
        Err(_) => PreferencesV1 {
            // A sealed part keeps the switch itself.
            hide_address: prefs.hide_address || (prefs.unreadable && prefs.sealed_private.is_none()),
            ..prefs.clone()
        },
    };
    let tmp_path = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(&on_disk).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("preferences encode: {e}"),
        )
    })?;
    {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&tmp_path, &path)?;
    if let Some(parent) = path.parent() {
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

#[cfg(test)]
fn session_public_key_hex_lower(ident: &DecryptedIdentity) -> String {
    ident.public_key_hex().to_lowercase()
}

#[cfg(test)]
fn verify_public_key_matches_session(
    ident: &DecryptedIdentity,
    public_key_hex: &str,
) -> Result<(), String> {
    let want = public_key_hex.trim().to_lowercase();
    let cur = session_public_key_hex_lower(ident);
    if want != cur {
        return Err("public_key_hex does not match unlocked identity".to_string());
    }
    Ok(())
}

/// Trim / single-line / max length — display hint only (not cryptographic).
pub fn sanitize_peer_display_alias(raw: &str) -> Option<String> {
    let mut t = raw.trim().to_string();
    if t.is_empty() {
        return None;
    }
    for ch in ['\n', '\r', '\t'] {
        t = t.replace(ch, " ");
    }
    const MAX: usize = 64;
    if t.len() > MAX {
        t.truncate(t.floor_char_boundary(MAX));
        while !t.is_empty() && t.ends_with(' ') {
            t.pop();
        }
    }
    let t = t.trim().to_string();
    if t.is_empty() { None } else { Some(t) }
}

pub(crate) fn copies_get(cfg: &StorageConfig) -> Result<CopySettings, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.copies))
}

pub(crate) fn copies_update(
    cfg: &StorageConfig,
    change: impl FnOnce(&mut CopySettings),
) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        change(&mut prefs.copies);
        save_preferences_v1(cfg, &prefs)
    })
}

pub(crate) fn categories_get(cfg: &StorageConfig) -> Result<Vec<Category>, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.categories))
}

pub(crate) fn categories_update<T>(
    cfg: &StorageConfig,
    change: impl FnOnce(&mut Vec<Category>) -> T,
) -> Result<T, KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        let out = change(&mut prefs.categories);
        save_preferences_v1(cfg, &prefs)?;
        Ok(out)
    })
}

/// The categories in the settings of a copy ([`export_for_copy`]).
pub(crate) fn categories_in_copy(copied: &serde_json::Value) -> Vec<Category> {
    CopiedPreferences::deserialize(copied).unwrap_or_default().private.categories
}

/// What a copy of the account takes along. Server addresses stay behind: they belong to the install.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct CopiedPreferences {
    private: PrivatePreferences,
    ui_locale: Option<String>,
}

pub(crate) fn export_for_copy(cfg: &StorageConfig) -> Result<serde_json::Value, KeystoreStorageError> {
    let prefs = with_prefs_io(|| load_preferences_v1(cfg))?;
    let copied = CopiedPreferences { private: prefs.private(), ui_locale: prefs.ui_locale };
    Ok(serde_json::to_value(copied).map_err(io::Error::other)?)
}

/// Take in the settings of [`export_for_copy`]. What was set here already stays.
pub(crate) fn import_from_copy(
    cfg: &StorageConfig,
    copied: &serde_json::Value,
) -> Result<(), KeystoreStorageError> {
    let copied = CopiedPreferences::deserialize(copied).unwrap_or_default();
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        prefs.take_missing(copied.private);
        prefs.ui_locale = prefs.ui_locale.or(copied.ui_locale);
        save_preferences_v1(cfg, &sanitize_loaded_preferences(prefs)?)
    })
}

pub fn availability_status_get(
    cfg: &StorageConfig,
) -> Result<Option<String>, KeystoreStorageError> {
    with_prefs_io(|| {
        let prefs = load_preferences_v1(cfg)?;
        Ok(prefs.availability_status.clone())
    })
}

pub fn availability_status_set(
    cfg: &StorageConfig,
    status_raw_utf8: &str,
) -> Result<Option<String>, KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        prefs.availability_status = sanitize_peer_display_alias(status_raw_utf8);
        let out = prefs.availability_status.clone();
        save_preferences_v1(cfg, &prefs)?;
        Ok(out)
    })
}

/// Read stored display alias for the **current unlocked** identity (must match [public_key_hex]).
#[cfg(test)]
pub fn peer_display_alias_get(
    cfg: &StorageConfig,
    session: &DecryptedIdentity,
    public_key_hex: &str,
) -> Result<Option<String>, KeystoreStorageError> {
    verify_public_key_matches_session(session, public_key_hex).map_err(|e| {
        KeystoreStorageError::Io(io::Error::new(io::ErrorKind::PermissionDenied, e))
    })?;
    let key = session_public_key_hex_lower(session);
    with_prefs_io(|| {
        let prefs = load_preferences_v1(cfg)?;
        Ok(prefs.peer_display_aliases.get(&key).cloned())
    })
}

/// Set or clear display alias for the **current unlocked** identity.
#[cfg(test)]
pub fn peer_display_alias_set(
    cfg: &StorageConfig,
    session: &DecryptedIdentity,
    public_key_hex: &str,
    alias_raw_utf8: &str,
) -> Result<Option<String>, KeystoreStorageError> {
    verify_public_key_matches_session(session, public_key_hex).map_err(|e| {
        KeystoreStorageError::Io(io::Error::new(io::ErrorKind::PermissionDenied, e))
    })?;
    let key = session_public_key_hex_lower(session);
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        if let Some(s) = sanitize_peer_display_alias(alias_raw_utf8) {
            prefs.peer_display_aliases.insert(key.clone(), s.clone());
            save_preferences_v1(cfg, &prefs)?;
            Ok(Some(s))
        } else {
            prefs.peer_display_aliases.remove(&key);
            save_preferences_v1(cfg, &prefs)?;
            Ok(None)
        }
    })
}

pub fn coord_settings_get(
    cfg: &StorageConfig,
) -> Result<(Option<String>, bool), KeystoreStorageError> {
    with_prefs_io(|| {
        let prefs = load_preferences_v1(cfg)?;
        Ok((prefs.coord_base_url.clone(), prefs.coord_insecure_tls))
    })
}

pub fn coord_settings_set(
    cfg: &StorageConfig,
    base_url: &str,
    insecure_tls: bool,
) -> Result<(), KeystoreStorageError> {
    let t = base_url.trim().trim_end_matches('/').to_string();
    if t.is_empty() {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "coord base url empty",
        )));
    }
    if t.chars().count() > MAX_COORD_BASE_URL_CHARS {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "coord base url too long",
        )));
    }
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        prefs.coord_base_url = Some(t);
        prefs.coord_insecure_tls = insecure_tls;
        save_preferences_v1(cfg, &prefs)
    })
}

pub fn ui_locale_get(cfg: &StorageConfig) -> Result<Option<String>, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.ui_locale))
}

pub fn ui_locale_set(cfg: &StorageConfig, locale: &str) -> Result<(), KeystoreStorageError> {
    let locale = locale.trim().to_string();
    if locale.is_empty() {
        return Err(KeystoreStorageError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "locale empty",
        )));
    }
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        prefs.ui_locale = Some(locale);
        save_preferences_v1(cfg, &prefs)
    })
}

pub(crate) fn untold_lock_get(cfg: &StorageConfig) -> Result<Option<String>, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.untold_lock))
}

pub(crate) fn untold_lock_set(cfg: &StorageConfig, lock: Option<String>) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        if prefs.untold_lock == lock {
            return Ok(());
        }
        prefs.untold_lock = lock;
        save_preferences_v1(cfg, &prefs)
    })
}

pub(crate) fn call_voice_get(cfg: &StorageConfig) -> Result<bool, KeystoreStorageError> {
    with_prefs_io(|| Ok(!load_preferences_v1(cfg)?.calls_without_voice))
}

pub(crate) fn call_voice_set(cfg: &StorageConfig, on: bool) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        prefs.calls_without_voice = !on;
        save_preferences_v1(cfg, &prefs)
    })
}

pub(crate) fn updates_by_themselves_get(cfg: &StorageConfig) -> Result<bool, KeystoreStorageError> {
    with_prefs_io(|| Ok(!load_preferences_v1(cfg)?.updates_by_hand))
}

pub(crate) fn updates_by_themselves_set(cfg: &StorageConfig, on: bool) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        prefs.updates_by_hand = !on;
        save_preferences_v1(cfg, &prefs)
    })
}

pub fn hide_address_get(cfg: &StorageConfig) -> Result<bool, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.hides_address()))
}

pub fn hide_address_set(cfg: &StorageConfig, hide: bool) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        prefs.hide_address = hide;
        prefs.unreadable = false;
        save_preferences_v1(cfg, &prefs)
    })
}

pub fn chat_list_width_get(cfg: &StorageConfig) -> Result<Option<f64>, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.chat_list_width))
}

pub fn chat_list_width_set(
    cfg: &StorageConfig,
    width: Option<f64>,
) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        prefs.chat_list_width = width.filter(|w| w.is_finite() && *w > 0.0);
        save_preferences_v1(cfg, &prefs)
    })
}

pub(crate) fn background_told_get(cfg: &StorageConfig) -> Result<u8, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.background_told))
}

pub(crate) fn background_told_set(cfg: &StorageConfig, step: u8) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        prefs.background_told = step;
        save_preferences_v1(cfg, &prefs)
    })
}

pub fn local_display_name_get(cfg: &StorageConfig) -> Result<Option<String>, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.local_display_name))
}

pub fn local_display_name_set(
    cfg: &StorageConfig,
    name_raw: &str,
) -> Result<Option<String>, KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        prefs.local_display_name = sanitize_peer_display_alias(name_raw);
        let out = prefs.local_display_name.clone();
        save_preferences_v1(cfg, &prefs)?;
        Ok(out)
    })
}

pub fn invite_without_name_get(cfg: &StorageConfig) -> Result<bool, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.invite_without_name))
}

pub fn invite_without_name_set(cfg: &StorageConfig, without: bool) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        prefs.invite_without_name = without;
        save_preferences_v1(cfg, &prefs)
    })
}

pub(crate) fn update_aside_get(cfg: &StorageConfig) -> Result<String, KeystoreStorageError> {
    with_prefs_io(|| Ok(load_preferences_v1(cfg)?.update_aside))
}

pub(crate) fn update_aside_set(cfg: &StorageConfig, mark: &str) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let mut prefs = load_preferences_v1(cfg)?;
        local_store::current_key()?;
        prefs.update_aside = mark.to_owned();
        save_preferences_v1(cfg, &prefs)
    })
}

/// Removes `preferences_v1.json` for [cfg] if present.
pub fn delete_preferences_v1_file(cfg: &StorageConfig) -> Result<(), KeystoreStorageError> {
    with_prefs_io(|| {
        let path = preferences_v1_path(cfg)?;
        if path.exists() {
            fs::remove_file(&path)?;
        }
        let tmp = path.with_extension("json.tmp");
        if tmp.exists() {
            let _ = fs::remove_file(&tmp);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create_or_unlock_identity_v1;
    use tempfile::TempDir;

    #[test]
    fn roundtrip_alias() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs").with_override_data_dir(td.path());
        let id = create_or_unlock_identity_v1(&cfg, "pw").unwrap();
        assert!(peer_display_alias_get(&cfg, &id, "not_hex").is_err());

        let sig = id.public_key_hex();
        assert_eq!(peer_display_alias_get(&cfg, &id, &sig).unwrap(), None);

        let stored = peer_display_alias_set(&cfg, &id, &sig, "  Alice  ").unwrap();
        assert_eq!(stored.as_deref(), Some("Alice"));

        assert_eq!(
            peer_display_alias_get(&cfg, &id, &sig).unwrap().as_deref(),
            Some("Alice")
        );

        let _ = peer_display_alias_set(&cfg, &id, &sig, "   ").unwrap();
        assert_eq!(peer_display_alias_get(&cfg, &id, &sig).unwrap(), None);
    }

    #[test]
    fn roundtrip_availability_status() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.status").with_override_data_dir(td.path());

        assert_eq!(availability_status_get(&cfg).unwrap(), None);
        let stored = availability_status_set(&cfg, "  Busy\nnow  ").unwrap();
        assert_eq!(stored.as_deref(), Some("Busy now"));
        assert_eq!(
            availability_status_get(&cfg).unwrap().as_deref(),
            Some("Busy now")
        );

        let cleared = availability_status_set(&cfg, "   ").unwrap();
        assert_eq!(cleared, None);
        assert_eq!(availability_status_get(&cfg).unwrap(), None);
    }

    #[test]
    fn address_stays_hidden_when_preferences_do_not_open() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.hide").with_override_data_dir(td.path());
        let path = preferences_v1_path(&cfg).unwrap();
        let hidden = || hide_address_get(&cfg).unwrap_or(true);
        assert!(!hidden(), "off by default");
        hide_address_set(&cfg, false).unwrap();
        ui_locale_set(&cfg, "hi").unwrap();
        assert!(!hidden());

        let sealed_by_another_key = r#"{"format_version":1,"sealed_private":"R0JTRUFMMQAAAAAA"}"#;
        for damaged in [sealed_by_another_key.as_bytes(), &[0xff, 0xfe, 0x00]] {
            fs::write(&path, damaged).unwrap();
            assert!(hidden());
            // Saving another setting must not make it look switched off.
            ui_locale_set(&cfg, "en").unwrap();
            assert!(hidden());
            // The person decides again.
            hide_address_set(&cfg, false).unwrap();
            assert!(!hidden());
        }
        for damaged in ["", "{\"format_version\":1,", "{\"format_version\":2}"] {
            fs::write(&path, damaged).unwrap();
            assert!(hidden(), "{damaged}");
        }
    }

    #[test]
    fn the_switch_is_sealed() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.hide.seal").with_override_data_dir(td.path());
        let path = preferences_v1_path(&cfg).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"format_version":1,"hide_address":true}"#).unwrap();
        seal_private_preferences(&cfg, None).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("hide_address"));
        assert!(hide_address_get(&cfg).unwrap());
        hide_address_set(&cfg, false).unwrap();
        assert!(!hide_address_get(&cfg).unwrap());
    }

    #[test]
    fn chat_list_width_is_sealed_and_comes_back() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.list").with_override_data_dir(td.path());
        let width = || chat_list_width_get(&cfg).unwrap();
        assert_eq!(width(), None);
        chat_list_width_set(&cfg, Some(312.0)).unwrap();
        ui_locale_set(&cfg, "hi").unwrap();
        assert_eq!(width(), Some(312.0));
        let file = fs::read_to_string(preferences_v1_path(&cfg).unwrap()).unwrap();
        assert!(!file.contains("chat_list_width"));
        chat_list_width_set(&cfg, None).unwrap();
        assert_eq!(width(), None);
        background_told_set(&cfg, 2).unwrap();
        ui_locale_set(&cfg, "en").unwrap();
        assert_eq!(background_told_get(&cfg).unwrap(), 2);
        assert!(!invite_without_name_get(&cfg).unwrap(), "the name is in it by default");
        invite_without_name_set(&cfg, true).unwrap();
        local_display_name_set(&cfg, "Asha").unwrap();
        assert!(invite_without_name_get(&cfg).unwrap());
        invite_without_name_set(&cfg, false).unwrap();
        assert!(!invite_without_name_get(&cfg).unwrap());
        update_aside_set(&cfg, "13").unwrap();
        ui_locale_set(&cfg, "hi").unwrap();
        assert_eq!(update_aside_get(&cfg).unwrap(), "13");
        update_aside_set(&cfg, "14").unwrap();
        assert_eq!(update_aside_get(&cfg).unwrap(), "14");
    }

    #[test]
    fn rejects_oversized_preferences_file() {
        use std::io::Write;
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.big").with_override_data_dir(td.path());
        let path = preferences_v1_path(&cfg).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut f = fs::File::create(&path).unwrap();
        f.write_all(&vec![b'x'; (MAX_PREFERENCES_JSON_BYTES as usize) + 1])
            .unwrap();
        drop(f);
        let err = load_preferences_v1(&cfg).unwrap_err();
        assert!(
            format!("{err:?}").contains("size limit"),
            "got {err:?}"
        );
    }

    #[test]
    fn load_sanitizes_corrupt_alias_and_drops_empty_url() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.sanitize").with_override_data_dir(td.path());
        let path = preferences_v1_path(&cfg).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(
            &path,
            r#"{
              "format_version": 1,
              "peer_display_aliases": { "AbC": "  Bob\n " },
              "coord_base_url": "   ",
              "availability_status": "  Ok\t ",
              "ui_locale": " en "
            }"#,
        )
        .unwrap();
        let p = load_preferences_v1(&cfg).unwrap();
        assert_eq!(p.peer_display_aliases.get("abc").map(String::as_str), Some("Bob"));
        assert_eq!(p.coord_base_url, None);
        assert_eq!(p.availability_status.as_deref(), Some("Ok"));
        assert_eq!(p.ui_locale.as_deref(), Some("en"));
    }

    #[test]
    fn a_long_name_is_cut_between_letters() {
        let name = sanitize_peer_display_alias(&"नदी ".repeat(20)).unwrap();
        assert!(name.len() <= 64 && name.starts_with("नदी नदी"));
    }

    #[test]
    fn coord_settings_rejects_oversized_url() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.url").with_override_data_dir(td.path());
        let long = format!("https://x/{}", "a".repeat(MAX_COORD_BASE_URL_CHARS));
        assert!(coord_settings_set(&cfg, &long, false).is_err());
    }

    #[test]
    fn load_recovers_preferences_tmp_after_interrupted_save() {
        use std::io::Write;
        use std::thread;
        use std::time::Duration;

        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.tmp").with_override_data_dir(td.path());
        let _ = availability_status_set(&cfg, "First").unwrap();
        let path = preferences_v1_path(&cfg).unwrap();
        let tmp_path = path.with_extension("json.tmp");
        let stale = fs::read_to_string(&path).unwrap();
        let _ = availability_status_set(&cfg, "Second").unwrap();
        let durable = fs::read_to_string(&path).unwrap();
        fs::write(&path, stale).unwrap();
        thread::sleep(Duration::from_millis(20));
        {
            let mut f = fs::File::create(&tmp_path).unwrap();
            f.write_all(durable.as_bytes()).unwrap();
            f.sync_all().unwrap();
        }
        let p = load_preferences_v1(&cfg).unwrap();
        assert_eq!(p.availability_status.as_deref(), Some("Second"));
        assert!(!tmp_path.exists());
    }

    #[test]
    fn load_rejects_invalid_utf8_without_recoverable_tmp() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.utf8").with_override_data_dir(td.path());
        let path = preferences_v1_path(&cfg).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, &[0xff, 0xfe, 0x00]).unwrap();
        let p = load_preferences_v1(&cfg).unwrap();
        assert_eq!(p.format_version, PREFERENCES_FORMAT_VERSION);
        assert!(p.peer_display_aliases.is_empty());
        assert_eq!(p.availability_status, None);
    }

    #[test]
    fn load_drops_pathological_alias_map_keys() {
        let td = TempDir::new().unwrap();
        let cfg = StorageConfig::new("dev.prefs.alias.key").with_override_data_dir(td.path());
        let path = preferences_v1_path(&cfg).unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let huge_key = "a".repeat(300);
        fs::write(
            &path,
            format!(
                r#"{{"format_version":1,"peer_display_aliases":{{"{huge_key}":"Bob","ok":"Ada"}}}}"#
            ),
        )
        .unwrap();
        let p = load_preferences_v1(&cfg).unwrap();
        assert!(!p.peer_display_aliases.contains_key(&huge_key));
        assert_eq!(p.peer_display_aliases.get("ok").map(String::as_str), Some("Ada"));
    }
}
