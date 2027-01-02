//! `ghalbol` is the **core** of GhalBol: keystore, P2P, messaging, contacts, transcripts, invites.
//!
//! **Makepad (`ghalbol_app`) is the UI** — see workspace `AGENTS.md` and `docs/DESIGN.md`.
//!
//! One device identity keypair (secp256k1, ed25519 or ecdsa-p256) signs and decrypts; it is
//! encrypted at rest with a key derived from an app-level password. The password is used
//! only to unlock local storage; it is never shared.
//!
//! **Text** (and voice notes, files) uses [`delivery_runtime`] + [`text_transport`]: the E2E
//! delivery mailbox. On **native** targets, [`p2p`] runs native connect for **voice/video calls**
//! (LAN direct via mDNS, WAN through the coord byte bridge). See `docs/DESIGN.md` § Goals.
//!
//! **Android:** the Makepad app and [`ANDROID_LIBRARY_NAMESPACE`] both use **`com.ghalbol`**
//! for packaging and the keystore data-directory root.

#[cfg(target_os = "android")]
mod android_camera;
#[cfg(any(target_os = "android", test))]
mod android_held;
mod android_biometric;
#[cfg(target_os = "ios")]
mod ios_biometric;
#[cfg(target_os = "ios")]
mod ios_calls;
#[cfg(target_os = "ios")]
mod ios_camera;
#[cfg(target_os = "ios")]
mod ios_wake;
#[cfg(target_os = "android")]
mod android_app;
#[cfg(target_os = "android")]
mod android_network;
mod address_privacy;
mod app_paths;
#[cfg(not(target_arch = "wasm32"))]
mod attach_v1;
#[cfg(not(target_arch = "wasm32"))]
pub use app_paths::detect_keystore_app_namespace;
#[cfg(not(target_arch = "wasm32"))]
mod background;
mod wake;
#[cfg(not(target_arch = "wasm32"))]
mod device_look;
#[cfg(not(target_arch = "wasm32"))]
mod categories;

mod chat_about;
mod chat_resync;
mod call_addr;
#[cfg(not(target_arch = "wasm32"))]
mod call_dial;
#[cfg(not(target_arch = "wasm32"))]
mod call_voice;
#[cfg(not(target_arch = "wasm32"))]
mod call_direct;
mod call_pace;
mod call_relay;
#[cfg(not(target_arch = "wasm32"))]
mod call_way;
#[cfg(not(target_arch = "wasm32"))]
mod call_servers;
#[cfg(not(target_arch = "wasm32"))]
mod call_history;
#[cfg(not(target_arch = "wasm32"))]
mod call_media;
#[cfg(not(target_arch = "wasm32"))]
mod call_media_key;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
mod call_pictures;
#[cfg(not(target_arch = "wasm32"))]
mod call_sig_v1;
#[cfg(not(target_arch = "wasm32"))]
mod call_state;
#[cfg(not(target_arch = "wasm32"))]
mod call_video;
#[cfg(not(target_arch = "wasm32"))]
mod connect;
mod connect_invite_v1;
mod contacts_file;
mod contacts_v1;
#[cfg(not(target_arch = "wasm32"))]
pub mod chat_time;
pub mod coord;
#[cfg(not(target_arch = "wasm32"))]
mod coord_dial;
#[cfg(not(target_arch = "wasm32"))]
mod coord_register_auth;
#[cfg(not(target_arch = "wasm32"))]
pub mod coord_runtime;
#[cfg(not(target_arch = "wasm32"))]
mod desktop_wake;
#[cfg(not(target_arch = "wasm32"))]
pub mod delivery_auth;
#[cfg(not(target_arch = "wasm32"))]
pub mod delivery_client;
#[cfg(not(target_arch = "wasm32"))]
pub mod delivery_msg_v1;
#[cfg(not(target_arch = "wasm32"))]
mod delivery_read_acks;
#[cfg(not(target_arch = "wasm32"))]
mod delivery_played_acks;
#[cfg(not(target_arch = "wasm32"))]
mod delivery_runtime;
#[cfg(not(target_arch = "wasm32"))]
pub mod reachability;
mod dm_event_handler;
mod dm_transcript_store;
mod dm_transcript_v1;
// Dev = local, release = production. `endpoint_policy` is `std`-only and is also compiled into
// `apps/ghalbol/build.rs` (bake-time check); `endpoint_guard` applies it at run time.
pub mod endpoint_policy;
#[cfg(not(target_arch = "wasm32"))]
mod endpoint_guard;
#[cfg(not(target_arch = "wasm32"))]
mod dm_transport;
mod drafts;
mod file_transfer;
mod flow_log;
pub mod i18n;
mod identity;
mod identity_sign;
#[cfg(any(target_os = "android", test))]
mod incoming_call_android;
#[cfg(not(target_arch = "wasm32"))]
mod incoming_call_notify;
mod device_key;
mod kept_open;
mod key_text;
mod keystore_v1;
mod local_media;
mod local_store;
mod flutter_upgrade;
mod local_upgrade;
#[cfg(not(target_arch = "wasm32"))]
mod message_notify;
#[cfg(target_os = "linux")]
mod linux_desktop_launch;
#[cfg(target_os = "linux")]
mod linux_update;
#[cfg(target_os = "linux")]
mod linux_notice;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod one_copy;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
mod call_tones;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
mod desktop_sounds;
#[cfg(not(target_arch = "wasm32"))]
pub mod sounds;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows"))]
mod desktop_notice;
#[cfg(target_vendor = "apple")]
mod apple_speech;
#[cfg(target_vendor = "apple")]
mod apple_notice;
#[cfg(target_os = "ios")]
mod ios_app;
#[cfg(target_os = "ios")]
mod ios_sounds;
#[cfg(target_os = "macos")]
mod mac_app;
#[cfg(target_os = "ios")]
pub use ios_app::copy_secret;
#[cfg(target_os = "macos")]
pub use mac_app::copy_secret;
#[cfg(target_os = "windows")]
mod windows_notice;
#[cfg(target_os = "windows")]
mod windows_store;
#[cfg(target_os = "windows")]
mod windows_window;
#[cfg(not(target_arch = "wasm32"))]
mod offline_seal_v1;
mod session_key_common;
#[cfg(not(target_arch = "wasm32"))]
mod text_transport;
#[cfg(not(target_arch = "wasm32"))]
mod wan_coord;
#[cfg(target_os = "linux")]
#[cfg(target_os = "linux")]
mod linux_network;
#[cfg(target_vendor = "apple")]
mod apple_network;
// Built for tests everywhere so its classifier is covered on Linux CI.
#[cfg(any(target_os = "windows", test))]
mod windows_network;
pub mod account_block;
mod account_copy;
pub mod message_proof;
pub mod receipt;
mod msg_v1;
mod multiaddr_local;
#[cfg(not(target_arch = "wasm32"))]
mod p2p_runtime;
mod peer_id_util;
pub mod photo;
pub mod photo_camera;
mod piece_file;
#[cfg(not(target_arch = "wasm32"))]
pub mod links;
#[cfg(not(target_arch = "wasm32"))]
pub mod web_links;
#[cfg(target_os = "macos")]
mod mac_update;
pub mod self_update;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod signed_release;
pub mod update_check;
#[cfg(not(target_arch = "wasm32"))]
pub mod problem_note;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod log_clean;
#[cfg(not(target_arch = "wasm32"))]
pub mod write_to_us;
mod preferences_v1;
mod public_key_util;
#[cfg(not(target_arch = "wasm32"))]
pub mod rustls_init;
#[cfg(not(target_arch = "wasm32"))]
mod session_runtime;
mod storage;
mod symmetric_seal;
#[cfg(not(target_arch = "wasm32"))]
mod transport_kem_v1;
mod voice_msg_v1;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
mod qr_luma;
#[cfg(target_os = "android")]
mod android_qr;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod desktop_media;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
mod voice_note;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
mod voice_level;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
mod voice_output;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
mod voice_player;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios", target_os = "windows", target_os = "android"))]
mod live_voice;

pub use identity::{Identity, IdentityAlgorithm, normalize_identity_wire, same_contact_identity};
pub use keystore_v1::{
    DecryptedIdentity, KeystoreError, KeystoreV1, KeystoreV1KdfParams, Libp2pIdentityError,
    create_keystore_v1, create_keystore_v1_from_secret,
    create_keystore_v1_from_secret_with_algorithm, create_keystore_v1_with_algorithm,
    parse_secret_key_hex, secret_key_hex_from_identity, unlock_keystore_v1,
};

pub use storage::{
    ANDROID_LIBRARY_NAMESPACE, KeystoreStorageError, StorageConfig, StoredKeystore,
    change_password_v1, reset_password_with_secret_hex_v1, create_or_unlock_identity_v1, create_or_unlock_identity_v1_with_algorithm,
    delete_stored_identity_v1, export_keystore_json_v1, import_identity_from_secret_hex_v1,
    import_identity_from_secret_hex_v1_with_algorithm, import_keystore_from_json_v1,
    keystore_v1_file_exists, load_keystore_v1, project_dirs_for_library,
    reset_first_time_identity_v1, reveal_secret_key_hex_v1, save_keystore_v1,
};

#[cfg(not(target_arch = "wasm32"))]
pub mod p2p;
#[cfg(not(target_arch = "wasm32"))]
pub use dm_event_handler::set_p2p_handler_context;
#[cfg(not(target_arch = "wasm32"))]
pub use dm_transport::DmDialAddr;
#[cfg(not(target_arch = "wasm32"))]
pub use session_runtime::session_unlocked;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
