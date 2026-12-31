//! Accounts with invented people and chats, for the pictures in the stores. Not a test: it is
//! written as one so that nothing of it gets into the app.
//!
//!   GHALBOL_DEMO_HOME=<folder> cargo test -p ghalbol_core --test demo_account noor -- --ignored
//!
//! writes the account "Noor" where the app looks for it when <folder> is its home folder; `mira`
//! instead of `noor` writes that of the friend, so that a call between the two works. The password
//! is [`PASSWORD`]. GHALBOL_DEMO_NAMESPACE names another copy of the app.
//!
//! The keys are public. Use the accounts with our own servers on the same computer only.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use ghalbol_core::host;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const PASSWORD: &str = "river lamp";

/// Name, private key (these two digits, 32 times), public key.
type Person = (&'static str, &'static str, &'static str);
const NOOR: Person = ("Noor", "11", "034f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa");
const MIRA: Person = ("Mira", "55", "029ac20335eb38768d2052be1dbbc3c8f6178407458e51e6b4ad22f1d91758895b");
const SAM: Person = ("Sam", "22", "02466d7fcae563e5cb09a0d1870bb580344804617879a14949cf22285f1bae3f27");
const DAD: Person = ("Dad", "33", "023c72addb4fdf09af94f0c94d7fe92a386a7e70cf8a1d85916386bb2535c7b1b1");
const LEA: Person = ("Lea", "44", "032c0b7cf95324a07d05398b240174dc0c2be444d96b159aa6c7f7b1e668680991");

/// Who writes, how many minutes ago, and what.
type Line = (Person, i64, &'static str);

const LAKE: &[Line] = &[
    (NOOR, 16, "Hi Mira, are we still on for Saturday?"),
    (MIRA, 14, "Yes! Ten at the lake? I can bring the boat."),
    (NOOR, 13, "Perfect. I bring breakfast"),
    (MIRA, 11, "Lea wants to come too"),
    (NOOR, 10, "The more the better"),
    (MIRA, 8, "Then it is a plan"),
    (MIRA, 7, "See you on Saturday!"),
];

fn write_account(own: Person, chats: &[(Person, &[Line])]) {
    let home = PathBuf::from(std::env::var("GHALBOL_DEMO_HOME").expect("GHALBOL_DEMO_HOME"));
    let namespace = std::env::var("GHALBOL_DEMO_NAMESPACE").unwrap_or("com.ghalbol.debug".into());
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: only one of these is run at a time, and no thread is started yet.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::remove_var("XDG_DATA_HOME");
    }
    let base = ghalbol_core::project_dirs_for_library().unwrap().data_local_dir().to_path_buf();
    let data = if cfg!(target_os = "linux") { base.with_file_name(&namespace) } else { base.join(&namespace) };
    assert!(data.starts_with(&home) && !data.exists(), "{} is there already", data.display());

    // As an early version saved them: the app encrypts both when the account is opened.
    let store = data.join("ghalbol");
    std::fs::create_dir_all(&store).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let mut contacts = Vec::new();
    let mut threads = serde_json::Map::new();
    for (other, lines) in chats {
        let (_, last, newest) = lines[lines.len() - 1];
        contacts.push(json!({
            "public_key_hex": other.2, "display_alias": other.0, "is_known": true,
            "last_message_preview": newest, "last_message_at_ms": now - last * 60_000,
        }));
        let lines: Vec<Value> = lines.iter().enumerate().map(|(n, (who, minutes_ago, text))| {
            let at = now - minutes_ago * 60_000;
            let mine = who.0 == own.0;
            json!({
                "local_id": format!("{}-{n}", other.0), "message_id": format!("{}-{n}", other.0),
                "text": text, "outgoing": mine, "delivery": if mine { "read" } else { "delivered" },
                "created_at_ms": at, "received_at_ms": at, "read_ack_sent": true,
            })
        }).collect();
        threads.insert(other.2.into(), lines.into());
    }
    write(&store.join("contacts_v1.json"), &json!({ &namespace: contacts }));
    write(&store.join("chat_transcript_v1.json"), &json!({ &namespace: threads }));

    let open = host::unlock_with_options(&namespace, PASSWORD, Some("secp256k1"), Some(&own.1.repeat(32)));
    assert_eq!(open.unwrap().public_key_hex, own.2);
    host::set_local_display_name(&namespace, own.0).unwrap();
    host::set_ui_locale(&namespace, "en").unwrap();
    host::copies_offer(&namespace, false);
    assert_eq!(host::list_roster(&namespace).unwrap().len(), chats.len());
    for (other, lines) in chats {
        assert_eq!(host::load_transcript(&namespace, other.2, 50).unwrap().lines.len(), lines.len());
    }
    host::lock();
    println!("{}", data.display());
}

fn write(path: &Path, content: &Value) {
    std::fs::write(path, content.to_string()).unwrap();
}

#[test]
#[ignore = "writes an account for pictures; needs GHALBOL_DEMO_HOME"]
fn noor() {
    let sam: &[Line] =
        &[(SAM, 95, "Dinner tonight?"), (NOOR, 92, "Gladly. The usual place?"), (SAM, 90, "See you at seven")];
    let dad: &[Line] = &[(NOOR, 1500, "Boarding now, all on time"), (DAD, 1496, "Call me when you land")];
    let lea: &[Line] = &[
        (LEA, 1700, "How did you like it?"),
        (NOOR, 1690, "Finished it in two evenings"),
        (LEA, 1688, "Then I have another one for you"),
    ];
    write_account(NOOR, &[(MIRA, LAKE), (SAM, sam), (DAD, dad), (LEA, lea)]);
}

#[test]
#[ignore = "writes an account for pictures; needs GHALBOL_DEMO_HOME"]
fn mira() {
    write_account(MIRA, &[(NOOR, LAKE)]);
}
