    use super::*;
    use crate::contacts_v1::{self, SavedContact};
    use crate::p2p_runtime::p2p_sync_ui_session;

    pub(super) struct Isolate {
        _lock: std::sync::MutexGuard<'static, ()>,
        _dir: tempfile::TempDir,
    }

    impl Isolate {
        pub(in crate::host) fn new() -> Self {
            let lock = crate::app_paths::test_storage_isolation_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let dir = tempfile::TempDir::new().unwrap();
            crate::app_paths::configure_android_data_directory(dir.path().to_str().unwrap());
            Self { _lock: lock, _dir: dir }
        }
    }

    impl Drop for Isolate {
        fn drop(&mut self) {
            let _ = lock();
            crate::app_paths::clear_test_data_directory();
        }
    }

    #[test]
    fn wrong_passwords_are_limited_everywhere_and_the_right_one_clears_them() {
        let _iso = Isolate::new();
        let ns = "test.host.attempts";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        for _ in 0..7 {
            assert!(reveal_secret(ns, "wrong lamp").is_err());
        }
        reveal_secret(ns, "river lamp").unwrap();
        for _ in 0..8 {
            assert!(reveal_secret(ns, "wrong lamp").is_err());
        }
        // Now even the right one has to wait, wherever it is typed.
        assert!(reveal_secret(ns, "river lamp").err().unwrap().contains("Too many"));
        assert!(unlock(ns, "river lamp").err().unwrap().contains("Too many"));
    }

    #[test]
    fn an_account_put_aside_is_found_again_by_its_password_or_key() {
        let iso = Isolate::new();
        let ns = "test.host.aside";
        let first = unlock_with_options(ns, "one", Some("ed25519"), None).unwrap().identity_wire;
        set_local_display_name(ns, "Zara").unwrap();
        let key = reveal_secret(ns, "one").unwrap().lines().last().unwrap().to_string();
        // What fails leaves everything as it was.
        assert!(start_over(ns, || unlock_with_options(ns, "", None, None)).is_err());
        assert_eq!(unlock(ns, "one").unwrap().identity_wire, first);
        let second = start_over(ns, || unlock_with_options(ns, "two", Some("secp256k1"), None)).unwrap().identity_wire;
        assert_ne!(first, second);
        lock();
        // Nobody's password changes nothing. Deleting takes only the password of what is here.
        assert!(unlock_with_options(ns, "three", None, None).unwrap_err().contains("Wrong password"));
        assert!(delete_identity(ns, "one").is_err());
        for (password, who, name) in [("two", &second, ""), ("one", &first, "Zara"), ("two", &second, "")] {
            lock();
            assert_eq!(&unlock_with_options(ns, password, None, None).unwrap().identity_wire, who);
            assert_eq!(local_display_name(ns), name);
        }
        assert_eq!(unlock_with_private_key(ns, &key, "ed25519", "four").unwrap().identity_wire, first);
        // On a screen for a new account the key brings back the settings too, and the old password
        // is gone for good.
        let back = start_over(ns, || unlock_with_options(ns, "five", Some("ed25519"), Some(&key))).unwrap();
        assert_eq!(back.identity_wire, first);
        assert_eq!(local_display_name(ns), "Zara");
        lock();
        assert!(unlock_with_options(ns, "four", None, None).is_err());
        unlock_with_options(ns, "five", None, None).unwrap();
        // A deleted account is gone; the other one is still there.
        let left = || {
            let names = std::fs::read_dir(iso._dir.path().join(ns)).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap());
            names.filter(|n| n.starts_with("keystore_v1.") && n.ends_with(".json")).count()
        };
        assert_eq!(left(), 2);
        delete_identity(ns, "five").unwrap();
        assert_eq!(left(), 1);
    }

    #[test]
    fn an_account_from_the_google_backup_is_part_of_the_choice() {
        let _iso = Isolate::new();
        let (old, ns) = ("test.host.choice.old", "test.host.choice.new");
        let first = unlock_with_options(old, "one", Some("secp256k1"), None).unwrap().public_key_hex;
        set_local_display_name(old, "Zara").unwrap();
        let file = account_file(old).unwrap();
        lock();
        let copy = _iso._dir.path().join(ns).join("copy");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(copy.join("found-account"), file).unwrap();
        assert!(found_copy(ns).is_some());
        let second = unlock_with_options(ns, "one", Some("secp256k1"), None).unwrap().public_key_hex;
        lock();
        assert!(other_account_here(ns));
        let all = accounts_with_password(ns, "one");
        assert_eq!(all.iter().map(|a| a.public_key_hex.as_str()).collect::<Vec<_>>(), [&second, &first]);
        assert_eq!(all[1].name, "Zara");
        assert_eq!(unlock_chosen(ns, "one", &first).unwrap().public_key_hex, first);
        lock();
        assert_eq!(accounts_with_password(ns, "one").len(), 2, "the newer one was put aside");
        assert_eq!(unlock_chosen(ns, "one", &second).unwrap().public_key_hex, second);
    }

    #[test]
    fn unsent_text_is_kept_encrypted() {
        let iso = Isolate::new();
        let ns = "test.host.drafts";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        assert!(drafts(ns).is_empty());
        let unsent = std::collections::HashMap::from([("02ab".to_string(), "see you at the bridge".to_string())]);
        save_drafts(ns, &unsent).unwrap();
        lock();
        unlock(ns, "river lamp").unwrap();
        assert_eq!(drafts(ns), unsent);
        let dir = iso._dir.path().join(ns).join("ghalbol");
        let files = || -> Vec<_> {
            std::fs::read_dir(&dir)
                .unwrap()
                .map(|f| f.unwrap().path())
                .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("drafts"))
                .collect()
        };
        assert_eq!(files().len(), 1);
        let raw = std::fs::read(&files()[0]).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"bridge" || w == b"\"02ab\""));
        save_drafts(ns, &Default::default()).unwrap();
        assert!(files().is_empty());
    }

    #[test]
    fn identity_invite_password_and_locale() {
        let _iso = Isolate::new();
        let ns = "test.host.production";
        assert!(!keystore_exists(ns));
        let session = unlock_with_options(ns, "correct horse", Some("secp256k1"), None).unwrap();
        assert!(keystore_exists(ns));
        assert!(session_unlocked());
        let joined = running_session(ns).unwrap();
        assert_eq!(joined.public_key_hex, session.public_key_hex);
        assert_eq!(joined.identity_wire, session.identity_wire);
        assert!(session.public_key_hex.len() >= 64);

        let revealed = reveal_secret(ns, "correct horse").unwrap();
        assert!(revealed.contains("secp256k1"));

        let exported = export_keystore(ns).unwrap();
        assert!(exported.contains("keystore") || exported.starts_with('{'));

        let (https, app) = invite_links(PEER, Some("Ada")).unwrap();
        assert!(https.contains("ghalbol.com/connect/"));
        assert!(app.starts_with("ghalbol://connect/"));

        let other = "test.host.production.peer";
        let joined = accept_invite(other, &app).unwrap();
        assert_eq!(joined, PEER);
        let roster = list_roster(other).unwrap();
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].title, "Ada");
        assert!(roster[0].is_known);
        set_blocked(other, &joined, true).unwrap();
        // Only unblocking lifts a block.
        rename_contact(other, &joined, "Ada L").unwrap();
        assert!(add_contact(other, &joined, None).is_err());
        assert!(accept_invite(other, &app).is_err());
        assert!(mark_known(other, &joined).is_err());
        let row = &list_roster(other).unwrap()[0];
        assert!(row.is_blocked && row.title == "Ada L");
        remove_contact(other, &joined).unwrap();
        let row = &list_roster(other).unwrap()[0];
        assert!(row.is_blocked && !row.is_known && row.title != "Ada L");
        set_blocked(other, &joined, false).unwrap();
        add_contact(other, &joined, None).unwrap();
        assert!(!list_roster(other).unwrap()[0].is_blocked);
        remove_contact(other, &joined).unwrap();
        assert!(list_roster(other).unwrap().is_empty());

        assert!(!password_change_untold(ns));
        assert!(change_password(ns, "wrong horse", "new horse").is_err());
        assert!(!password_change_untold(ns));
        let old_lock = crate::storage::load_keystore_v1(&cfg(ns)).unwrap().unwrap().keystore;
        change_password(ns, "correct horse", "new horse").unwrap();
        assert!(password_change_untold(ns), "stopped before the message");
        let new_lock = crate::storage::load_keystore_v1(&cfg(ns)).unwrap().unwrap().keystore;
        crate::storage::save_keystore_v1(&cfg(ns), &old_lock).unwrap();
        assert!(!password_change_untold(ns), "stopped before the new lock was saved");
        crate::storage::save_keystore_v1(&cfg(ns), &new_lock).unwrap();
        password_change_told(ns);
        assert!(!password_change_untold(ns));
        assert!(reveal_secret(ns, "new horse").is_ok());
        assert!(reveal_secret(ns, "correct horse").is_err());

        set_ui_locale(ns, "hi").unwrap();
        assert_eq!(ui_locale(ns).as_deref(), Some("hi"));

        delete_identity(ns, "new horse").unwrap();
        assert!(!keystore_exists(ns));
        assert!(!session_unlocked());
        assert!(running_session(ns).is_none());
        assert_eq!(ui_locale(ns).as_deref(), Some("hi"), "the language belongs to the device");
    }

    const PEER: &str = "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784";

    #[test]
    fn a_shared_invitation_says_who_sends_it_and_opens_when_pasted() {
        let (link, _) = invite_links(PEER, Some("Ada")).unwrap();
        let named = invitation_message(&link, Some("Ada"));
        assert!(named.contains("Ada!\n") && named.contains("GhalBol") && named.ends_with(&format!("\n{link}")));
        assert_eq!(invite_preview(&named).unwrap(), (PEER.into(), Some("Ada".into())));

        let (link, _) = invite_links(PEER, None).unwrap();
        let unnamed = invitation_message(&link, None);
        assert!(!unnamed.contains("Ada") && !unnamed.contains('{'));
        assert_eq!(invite_preview(&unnamed).unwrap(), (PEER.into(), None));
    }

    #[test]
    fn a_shared_contact_does_not_rename_somebody_already_here() {
        let _iso = Isolate::new();
        let ns = "test.host.shared.contact";
        let title = || list_roster(ns).unwrap()[0].title.clone();
        let link = |name| invite_links(PEER, name).unwrap().0;
        accept_invite(ns, &link(None)).unwrap();
        // Until now without a name.
        accept_invite(ns, &format!("Ada\n{}", link(Some("Ada")))).unwrap();
        assert_eq!(title(), "Ada");
        accept_invite(ns, &link(Some("Somebody else"))).unwrap();
        assert_eq!(title(), "Ada");
        // Removed and added again, the name in the link counts.
        remove_contact(ns, PEER).unwrap();
        accept_invite(ns, &link(Some("Ada L"))).unwrap();
        assert_eq!(title(), "Ada L");
    }

    #[test]
    fn a_key_names_its_algorithm() {
        assert_eq!(key_algorithm(PEER).unwrap(), "secp256k1");
        for algorithm in ["secp256k1", "ed25519", "ecdsa-p256"] {
            let _iso = Isolate::new();
            let me = unlock_with_options("test.host.algorithm", "river lamp", Some(algorithm), None).unwrap();
            assert_eq!(key_algorithm(&me.identity_wire).unwrap(), algorithm);
        }
    }

    #[test]
    fn your_own_invitation_adds_nobody() {
        for algorithm in ["secp256k1", "ed25519", "ecdsa-p256"] {
            let _iso = Isolate::new();
            let ns = "test.host.own.invite";
            let me = unlock_with_options(ns, "river lamp", Some(algorithm), None).unwrap();
            let (https, app) = invite_links(&me.identity_wire, Some("Me")).unwrap();
            assert_eq!(invite_preview(&https).unwrap(), (me.identity_wire.clone(), Some("Me".into())));
            for link in [&https, &app, &me.identity_wire] {
                assert_eq!(accept_invite(ns, link).unwrap_err(), OWN_INVITATION, "{algorithm}");
            }
            assert!(contacts_v1::list_contacts(ns).unwrap().is_empty());
        }
        assert_eq!(crate::i18n::message_key(OWN_INVITATION).unwrap().0, "msg_own_invitation");
    }

    /// Earlier versions let people add themselves.
    #[test]
    fn an_own_entry_shows_only_with_messages() {
        let _iso = Isolate::new();
        let ns = "test.host.own.entry";
        let me = unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        unknown_peer(ns);
        let mut own = contacts_v1::list_contacts(ns).unwrap().remove(0);
        own.public_key_hex = me.identity_wire;
        contacts_v1::upsert_contact(ns, own.clone()).unwrap();
        assert_eq!(contacts_v1::list_contacts(ns).unwrap().len(), 2);
        assert_eq!(list_roster(ns).unwrap().len(), 1);
        own.last_message_at_ms = Some(1);
        contacts_v1::upsert_contact(ns, own).unwrap();
        assert_eq!(list_roster(ns).unwrap().len(), 2);
    }

    #[test]
    fn with_one_chat_open_nobody_else_is_named() {
        let _iso = Isolate::new();
        let ns = "test.host.name_only";
        const PEER: &str = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
        const OTHER: &str = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";
        crate::set_p2p_handler_context(ns);
        add_contact(ns, PEER, Some("Ada")).unwrap();
        add_contact(ns, OTHER, Some("Bo")).unwrap();
        assert!(!names_only_one());
        name_only(Some(PEER));
        assert!(names_only_one());
        assert_eq!((peer_display_name(PEER), peer_display_name(OTHER)), ("Ada".into(), "GhalBol".into()));
        name_only(None);
        assert!(!names_only_one());
        assert_eq!(peer_display_name(OTHER), "Bo");
        crate::dm_event_handler::clear_p2p_handler_context();
    }

    #[test]
    fn a_contact_added_again_keeps_hide_my_address() {
        let _iso = Isolate::new();
        let ns = "test.host.hide.again";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        add_contact(ns, PEER, Some("Ada")).unwrap();
        set_contact_hide_address(ns, PEER, true).unwrap();
        remove_contact(ns, PEER).unwrap();
        // Gone from everything that goes through the contacts.
        assert!(contacts_v1::list_contacts(ns).unwrap().is_empty());
        assert!(contacts_v1::find_by_public_key(ns, PEER).unwrap().is_none());
        // A message from them shows an unknown person, and the choice is still there.
        contacts_v1::upsert_contact(ns, SavedContact::unknown(PEER.into())).unwrap();
        contacts_v1::record_inbound_preview(ns, PEER, "hi", true, Some(1)).unwrap();
        let row = list_roster(ns).unwrap().remove(0);
        assert!(!row.is_known && row.hide_address && row.title != "Ada");
        remove_contact(ns, PEER).unwrap();
        add_contact(ns, PEER, Some("Ada")).unwrap();
        assert!(list_roster(ns).unwrap()[0].hide_address);
        // Switched off, nothing is left behind.
        set_contact_hide_address(ns, PEER, false).unwrap();
        remove_contact(ns, PEER).unwrap();
        add_contact(ns, PEER, None).unwrap();
        assert!(!list_roster(ns).unwrap()[0].hide_address);
    }

    #[test]
    fn a_contact_added_again_shows_the_newest_message_in_the_chat_list() {
        let _iso = Isolate::new();
        let ns = "test.host.preview.again";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        add_contact(ns, PEER, Some("Ada")).unwrap();
        assert!(list_roster(ns).unwrap()[0].preview.is_empty());
        for (id, text, at) in [("m1", "first", 1000), ("m2", "second", 2000)] {
            let line = serde_json::json!({
                "local_id": id, "message_id": id, "text": text, "outgoing": false, "created_at_ms": at,
            });
            let line = crate::dm_transcript_store::StoredChatLine::from_json(&line).unwrap();
            crate::dm_transcript_store::append_if_new(ns, PEER, line).unwrap();
        }
        remove_contact(ns, PEER).unwrap();
        add_contact(ns, PEER, Some("Ada")).unwrap();
        let row = list_roster(ns).unwrap().remove(0);
        assert_eq!((row.preview.as_str(), row.unread), ("second", 0));
        let kept = contacts_v1::find_by_public_key(ns, PEER).unwrap().unwrap();
        assert_eq!(kept.last_message_at_ms, Some(2000));
    }

    #[test]
    fn it_is_my_turn_after_their_message_until_i_answer_or_need_not() {
        let _iso = Isolate::new();
        let ns = "test.host.turn";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        add_contact(ns, PEER, Some("Ada")).unwrap();
        let turn = || list_roster(ns).unwrap()[0].your_turn;
        let theirs = |at| contacts_v1::record_inbound_preview(ns, PEER, "hi", true, Some(at)).unwrap();
        assert!(!turn());
        theirs(10);
        clear_unread(ns, PEER);
        assert!(turn(), "reading it is not answering it");
        contacts_v1::record_thread_message_preview(ns, PEER, "hello", false, Some(20)).unwrap();
        assert!(!turn());
        // Written before the answer, but it came later.
        theirs(15);
        assert!(!turn());
        theirs(30);
        assert!(turn());
        no_reply_needed(ns, PEER).unwrap();
        assert!(!turn());
        theirs(40);
        assert!(turn());
        crate::dm_event_handler::refresh_preview(ns, PEER, PEER);
        assert!(!turn(), "nothing is left to answer");
    }

    fn unknown_peer(ns: &str) {
        contacts_v1::upsert_contact(
            ns,
            SavedContact {
                public_key_hex: PEER.into(),
                display_alias: None,
                availability_status: None,
                last_message_preview: None,
                last_message_at_ms: None,
                unread_count: 0,
                created_at_ms: None,
                updated_at_ms: None,
                is_known: false,
                is_blocked: true,
                chat_room_exit_at_ms: None,
                hide_address: false,
                your_turn: false,
                muted_until_ms: None,
                categories: Vec::new(),
                imported: false,
            },
        )
        .unwrap();
    }

    #[test]
    fn outbound_send_marks_an_unknown_contact_known() {
        let _iso = Isolate::new();
        let ns = "test.host.trust";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        unknown_peer(ns);
        for blocked in [true, false] {
            set_blocked(ns, PEER, blocked).unwrap();
            assert!(send_text(PEER, "hello").is_err());
            let row = list_roster(ns).unwrap().into_iter().next().unwrap();
            assert_eq!((row.is_known, row.is_blocked), (!blocked, blocked));
        }
        set_blocked(ns, PEER, true).unwrap();
        assert_eq!(send_text(PEER, "hello").unwrap_err(), "Blocked");
        assert_eq!(start_voice_call(PEER).unwrap_err(), "Blocked");
        assert_eq!(start_video_call(PEER).unwrap_err(), "Blocked");
        lock();
        assert!(!session_unlocked());
    }

    #[test]
    fn a_notice_is_answered_only_in_an_open_app_and_to_a_contact() {
        use crate::message_notify::may_reply;
        let _iso = Isolate::new();
        let ns = "test.host.notice";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        crate::dm_event_handler::set_p2p_handler_context(ns);
        set_app_locked(false);
        unknown_peer(ns);
        assert!(!may_reply(PEER));
        set_blocked(ns, PEER, false).unwrap();
        assert!(!may_reply(PEER), "a stranger");
        mark_known(ns, PEER).unwrap();
        assert!(may_reply(PEER));
        set_app_locked(true);
        assert!(!may_reply(PEER));
        set_app_locked(false);
        name_only(Some(PEER));
        assert!(!may_reply(PEER));
        name_only(None);
        let stolen = crate::create_keystore_v1("pw", None).unwrap().1;
        let wire = stolen.identity_wire();
        add_contact(ns, &wire, None).unwrap();
        assert!(may_reply(&wire));
        let block = crate::account_block::Statement::sign(&stolen, 1_798_875_000_000).unwrap();
        crate::account_block::note(ns, block).unwrap();
        assert!(!may_reply(&wire), "its account was blocked for good");
        set_app_locked(true);
        crate::dm_event_handler::clear_p2p_handler_context();
    }

    #[test]
    fn a_tapped_notice_opens_its_chat_or_the_list() {
        let _iso = Isolate::new();
        let ns = "test.host.tapped";
        const OTHER: &str = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";
        for peer in [PEER, OTHER] {
            add_contact(ns, peer, None).unwrap();
        }
        let tap = |chat: &str| {
            crate::message_notify::chat_tapped(chat);
            take_tapped_notice(ns)
        };
        assert_eq!(tap(&format!(" {OTHER} ")), Some(Tapped::Chat(OTHER.into())));
        assert_eq!(take_tapped_notice(ns), None, "only once");
        assert_eq!(tap(PEER), Some(Tapped::Chat(PEER.into())));
        // Never the chat that happened to be open: a bundle of several people, a notice of another
        // account, and one of somebody who is blocked by now.
        assert_eq!(tap(""), Some(Tapped::Chats));
        assert_eq!(tap("not a key"), Some(Tapped::Chats));
        set_blocked(ns, OTHER, true).unwrap();
        assert_eq!(tap(OTHER), Some(Tapped::Chats));
    }

    #[test]
    fn a_search_finds_words_of_every_chat() {
        let _iso = Isolate::new();
        let ns = "test.host.search";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        add_contact(ns, PEER, Some("Ada")).unwrap();
        for (i, text) in ["The boat is at the lake", "Which boat?", "The red one"].into_iter().enumerate() {
            crate::dm_transcript_store::append_if_new(ns, PEER, text_line(&format!("mid{i}"), text, 1000 + i as i64)).unwrap();
        }
        let found = |words: &str, limit| -> Vec<String> {
            search_messages(ns, words, limit).unwrap().into_iter().map(|f| f.message_id).collect()
        };
        assert_eq!(found("BOAT", 10), ["mid1", "mid0"]);
        assert_eq!(found("boat", 1), ["mid1"]);
        assert_eq!(found("lake boat", 10), ["mid0"]);
        assert!(found("harbour", 10).is_empty());
        let mut photo = text_line("photo", "IMG_2041.jpg", 5000);
        photo.msg_kind = "attachment_offer".into();
        photo.caption = Some("Evening at the harbour".into());
        crate::dm_transcript_store::append_if_new(ns, PEER, photo).unwrap();
        assert_eq!(found("harbour", 10), ["photo"]);
        assert_eq!(found("img_2041", 10), ["photo"]);
        set_blocked(ns, PEER, true).unwrap();
        assert!(found("boat", 10).is_empty());
    }

    fn text_line(id: &str, text: &str, at: i64) -> crate::dm_transcript_store::StoredChatLine {
        crate::dm_transcript_store::StoredChatLine {
            local_id: id.into(),
            text: text.into(),
            outgoing: false,
            from: None,
            message_id: Some(id.into()),
            delivery: "delivered".into(),
            created_at_ms: Some(at),
            received_at_ms: Some(at),
            read_ack_sent: false,
            played_ack_sent: false,
            no_proof: false,
            proof: None,
            receipt: None,
            about: None,
            msg_kind: "text".into(),
            duration_ms: None,
            audio_path: None,
            file_name: None,
            mime_type: None,
            size_bytes: None,
            local_path: None,
            caption: None,
        }
    }

    #[test]
    fn send_text_rejects_oversized_body() {
        let _iso = Isolate::new();
        let ns = "test.host.bigtext";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        unknown_peer(ns);
        let huge = "a".repeat(MAX_TEXT_DM_BYTES + 1);
        let err = send_text(PEER, &huge).unwrap_err();
        assert!(err.contains("longer than"));
        lock();
    }

    #[test]
    fn availability_presets_persist_and_cap_at_64() {
        let _iso = Isolate::new();
        let ns = "test.host.status";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        set_availability_status("Busy").unwrap();
        assert_eq!(availability_status(), "Busy");
        set_availability_status("").unwrap();
        assert!(availability_status().is_empty());
        let long = "x".repeat(80);
        set_availability_status(&long).unwrap();
        assert_eq!(availability_status().len(), 64);
    }

    #[test]
    fn transcript_page_keeps_delivery_and_has_more() {
        let _iso = Isolate::new();
        let ns = "test.host.transcript";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        for i in 0..4 {
            crate::dm_transcript_store::append_if_new(
                ns,
                PEER,
                crate::dm_transcript_store::StoredChatLine {
                    local_id: format!("l{i}"),
                    text: format!("m{i}"),
                    outgoing: true,
                    from: None,
                    message_id: Some(format!("mid{i}")),
                    delivery: if i == 3 { "read" } else { "pending" }.into(),
                    created_at_ms: Some(1000 + i),
                    received_at_ms: None,
                    read_ack_sent: false,
                    played_ack_sent: false,
                    no_proof: false,
                    proof: None,
                    receipt: None,
                    about: None,
                    msg_kind: "text".into(),
                    duration_ms: None,
                    audio_path: None,
                    file_name: None,
                    caption: None,
                    mime_type: None,
                    size_bytes: None,
                    local_path: None,
                },
            )
            .unwrap();
        }
        let page = load_transcript(ns, PEER, 2).unwrap();
        assert!(page.has_more);
        assert_eq!(page.lines.len(), 2);
        assert_eq!(page.lines[1].text, "m3");
        assert_eq!(page.lines[1].delivery, "read");
        let full = load_transcript(ns, PEER, 10).unwrap();
        assert!(!full.has_more);
        assert_eq!(full.lines.len(), 4);
    }

    #[cfg(target_os = "android")]
    #[test]
    fn android_close_room_keeps_background_read_gate_off() {
        crate::p2p::set_app_ui_visible(false);
        crate::p2p::sync_foreground_peer_now(Some(PEER.into()));
        set_open_room(None);
        assert!(!crate::p2p::app_ui_visible());
        crate::p2p::set_app_ack_read_enabled(false);
        crate::p2p::set_app_ui_visible(true);
        crate::p2p::sync_foreground_peer_now(None);
    }

    #[test]
    fn set_open_room_pins_foreground_peer_for_hub_unread_policy() {
        crate::p2p::sync_foreground_peer_now(None);
        crate::p2p::set_app_ack_read_enabled(false);
        set_open_room(Some(PEER));
        assert_eq!(
            crate::p2p::live_foreground_peer_pk().as_deref(),
            Some(PEER)
        );
        crate::p2p::sync_foreground_peer_now(None);
        crate::p2p::set_app_ack_read_enabled(false);
    }

    #[test]
    fn hidden_room_does_not_send_a_new_read_ack() {
        let _iso = Isolate::new();
        crate::p2p::sync_foreground_peer_now(Some(PEER.into()));
        let _ = p2p_sync_ui_session(true, Some(PEER));
        let hidden = p2p_sync_ui_session(false, Some(PEER));
        assert_eq!(hidden.get("ok").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(hidden.get("read_receipts").and_then(|v| v.as_bool()), Some(false));
        assert!(!crate::p2p::may_send_read_ack_for_contact_pk(PEER));
        assert_eq!(
            crate::p2p::live_foreground_peer_pk().as_deref(),
            Some(PEER)
        );
        crate::p2p::sync_foreground_peer_now(None);
        crate::p2p::set_app_ack_read_enabled(false);
        crate::p2p::set_app_ui_visible(true);
    }

    #[cfg(target_os = "android")]
    #[test]
    fn android_open_room_while_backgrounded_keeps_read_gate_off() {
        crate::p2p::set_app_ui_visible(false);
        crate::p2p::set_app_ack_read_enabled(false);
        set_open_room(Some(PEER));
        assert_eq!(
            crate::p2p::live_foreground_peer_pk().as_deref(),
            Some(PEER)
        );
        assert!(!crate::p2p::may_send_read_ack_for_contact_pk(PEER));
        set_open_room(None);
        crate::p2p::set_app_ui_visible(true);
        crate::p2p::set_app_ack_read_enabled(false);
    }

    #[test]
    fn speaker_switch_changes_desktop_playback() {
        set_speaker(false);
        assert!(!crate::call_media::loudspeaker_on());
        set_speaker(true);
        assert!(crate::call_media::loudspeaker_on());
    }

    #[test]
    fn save_and_open_reject_path_climb() {
        assert!(save_attachment("../etc/passwd").is_err());
        assert!(open_local_file("../etc/passwd").is_err());
        assert!(open_local_file("").is_err());
        assert!(read_picked_file("../etc/passwd", 1024).is_err());
        assert!(read_picked_file("", 1024).is_err());
        assert!(read_picked_file("ok\0bad", 1024).is_err());
    }

    #[test]
    fn open_local_file_only_under_ui_store() {
        use std::fs;
        let _iso = Isolate::new();
        let ns = "test.host.openpath";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        let cfg = crate::app_paths::storage_config_for_namespace(ns);
        let ui = crate::app_paths::ui_data_dir(&cfg).unwrap();
        fs::create_dir_all(ui.join("attach")).unwrap();
        let inside = ui.join("attach").join("doc.txt");
        fs::write(&inside, b"hi").unwrap();
        assert!(open_local_file(inside.to_str().unwrap()).is_ok());
        assert!(open_local_file("/etc/hosts").is_err());
        let program = ui.join("attach").join("holiday.jpg.EXE");
        fs::write(&program, b"MZ").unwrap();
        assert!(file_can_run(program.to_str().unwrap()));
        assert!(open_local_file(program.to_str().unwrap()).is_err());
        lock();
    }

    #[test]
    fn a_password_is_the_choice_of_its_owner() {
        let _iso = Isolate::new();
        let ns = "test.host.anypw";
        unlock_with_options(ns, "1", None, None).unwrap();
        let mut current = "1";
        for new in ["a", "password", "1234", "अ", "अ"] {
            change_password(ns, current, new).unwrap();
            unlock(ns, new).unwrap();
            current = new;
        }
        assert!(change_password(ns, current, " ").is_err());
        let backup = export_keystore(ns).unwrap();
        import_keystore("test.host.anypw.restored", current, &backup).unwrap();
        let secret = crate::reveal_secret_key_hex_v1(
            &crate::app_paths::storage_config_for_namespace(ns),
            current,
        )
        .unwrap()
        .0;
        unlock_with_private_key(ns, &secret, "secp256k1", "0").unwrap();
        unlock(ns, "0").unwrap();
        lock();
    }

    #[test]
    fn unlock_rejects_blank_password_when_keystore_exists() {
        let _iso = Isolate::new();
        let ns = "test.host.blankpw";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        lock();
        let err = unlock(ns, "   ").unwrap_err();
        assert!(err.contains("required"));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn desktop_open_room_turns_read_gate_on() {
        crate::p2p::sync_foreground_peer_now(None);
        crate::p2p::set_app_ui_visible(true);
        crate::p2p::set_app_ack_read_enabled(false);
        set_open_room(Some(PEER));
        assert!(crate::p2p::may_send_read_ack_for_contact_pk(PEER));
        set_open_room(None);
        crate::p2p::sync_foreground_peer_now(None);
        crate::p2p::set_app_ack_read_enabled(false);
    }

    #[test]
    fn add_contact_rejects_malformed_public_key() {
        let _iso = Isolate::new();
        let ns = "test.host.addpk";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        let err = add_contact(ns, "not-a-valid-key", Some("Eve")).unwrap_err();
        assert!(err.contains("not valid"));
        assert!(list_roster(ns).unwrap().is_empty());
        lock();
    }

    #[test]
    fn send_text_rejects_invalid_peer_before_outbound() {
        let _iso = Isolate::new();
        let ns = "test.host.badpeer";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        unknown_peer(ns);
        let err = send_text("deadbeef", "hello").unwrap_err();
        assert!(err.contains("not valid"));
        let row = list_roster(ns).unwrap().into_iter().next().unwrap();
        assert!(!row.is_known);
        lock();
    }

    #[test]
    fn send_voice_note_rejects_empty_opus_and_bad_duration() {
        let _iso = Isolate::new();
        let ns = "test.host.voicegate";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        assert!(
            send_voice_note(PEER, 0, vec![1])
                .unwrap_err()
                .contains("duration")
        );
        assert!(
            send_voice_note(
                PEER,
                crate::voice_msg_v1::VOICE_MAX_DURATION_MS + 1,
                vec![1]
            )
            .unwrap_err()
            .contains("duration")
        );
        assert!(
            send_voice_note(PEER, 1000, Vec::new())
                .unwrap_err()
                .contains("empty")
        );
        lock();
    }

    #[test]
    fn fetch_rejects_bad_message_ids() {
        assert!(
            fetch_attachment(PEER, "")
                .unwrap_err()
                .contains("not valid")
        );
        assert!(
            fetch_attachment("bad-peer", "offer-1")
                .unwrap_err()
                .contains("not valid")
        );
    }

    #[test]
    fn send_attachment_rejects_missing_and_climbing_paths() {
        let _iso = Isolate::new();
        let ns = "test.host.attachgate";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        assert!(
            send_attachment(PEER, "../etc/passwd", "")
                .unwrap_err()
                .contains("not allowed")
        );
        assert!(
            send_attachment(PEER, " ", "")
                .unwrap_err()
                .contains("required")
        );
        lock();
    }

    #[test]
    fn start_network_rejects_unsafe_namespace() {
        assert!(
            start_network("../escape")
                .unwrap_err()
                .contains("not valid")
        );
    }

    #[test]
    fn load_transcript_rejects_invalid_peer_and_clamps_zero_limit() {
        let _iso = Isolate::new();
        let ns = "test.host.txclamp";
        unlock_with_options(ns, "river lamp", Some("secp256k1"), None).unwrap();
        let err = load_transcript(ns, "deadbeef", 10).err().expect("expected err");
        assert!(err.contains("not valid"));
        crate::dm_transcript_store::append_if_new(
            ns,
            PEER,
            crate::dm_transcript_store::StoredChatLine {
                local_id: "only".into(),
                text: "one".into(),
                outgoing: true,
                from: None,
                message_id: Some("mid-only".into()),
                delivery: "pending".into(),
                created_at_ms: Some(1),
                received_at_ms: None,
                read_ack_sent: false,
                played_ack_sent: false,
                no_proof: false,
                proof: None,
                receipt: None,
                about: None,
                msg_kind: "text".into(),
                duration_ms: None,
                audio_path: None,
                file_name: None,
                caption: None,
                mime_type: None,
                size_bytes: None,
                local_path: None,
            },
        )
        .unwrap();
        let page = load_transcript(ns, PEER, 0).unwrap();
        assert_eq!(page.lines.len(), 1);
        lock();
    }

    #[test]
    fn start_voice_call_rejects_invalid_peer() {
        assert!(
            start_voice_call("zz")
                .unwrap_err()
                .contains("not valid")
        );
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn decode_qr_file_rejects_empty_and_climbing_paths() {
        assert!(
            decode_qr_file("  ")
                .unwrap_err()
                .contains("No picture")
        );
        assert!(
            decode_qr_file("../secret.png")
                .unwrap_err()
                .contains("No picture")
        );
    }
