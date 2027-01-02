# GhalBol app — language packs: what a native speaker should check

All 113 packs in `ghalbol_core/translations/` were written on 2026-12-19 by Claude (no human
translator). They pass the format tests (every key, placeholders, nothing left in English), but
wording has not been read by native speakers. Notes below are the translators' own doubts, per pack.

**Added 2026-12-24, also unread:** `forgot_password` and `msg_key_other_identity` in every pack, and
`msg_reveal_key_warning` shortened to say that the private key alone is enough.

**Most in need of a native rewrite or full review:** `lep` (Lepcha, Latin transliteration; no
Lepcha-script font in the app), `trp` (Kokborok), `sat` (Santali), `tcy` (Tulu), `qu` (Quechua),
`gn` (Guarani), `grt` (Garo), `kha` (Khasi), `xh` (Xhosa), `mni` (Manipuri), `brx` (Bodo).

**Right-to-left:** every line of Arabic, Urdu, Persian, Hebrew, Pashto, Sindhi, Kashmiri and
Dhivehi text starts with U+200F (`i18n::rtl_marks`), so Makepad lays the paragraph out right to
left: the full stop sits on the left and "label: value" reads in RTL order (checked on screen in
Arabic and Urdu). The Makepad patches for this, for right-to-left text in fields, for rows
high enough for the letters of every script, and for line breaks (no full stop alone on a line; Thai, Lao, Khmer and Burmese break at spaces, not inside
words) are the list in `scripts/makepad-text-patches.sh`; the Android, web and desktop scripts all
apply it. A run of Thai, Lao, Khmer or Burmese wider than a whole row still breaks anywhere, so
write spaces between phrases; a zero-width space marks a further place to break. `old_ask_text` goes
out as a message and has none. A test finds other phrases longer than 30 characters. The breaks in
these four packs were placed with a word list and looked over by a machine, not by a native speaker.
The Android first-launch "Compiling shaders" screen is Makepad's and stays English.

**Status (2026-12-20):**
- Done: all 113 packs written and passing the tests; engine errors, status lines and notifications
  translated; right-to-left paragraphs (see above); Makepad crash on RTL text fixed.
- Khaynjo glossary issues found here were fixed on Khaynjo `main` (ce1d21e; recorded in Khaynjo
  `docs/DEV.md` § Languages): sr, ps, ms, tk, si, trp, and Unlock = Open in bho/awa/mai/kok.
  Still open there: kha "Badien" for Back (needs a Khasi speaker), yo tone marks (full rewrite).
- 2026-12-24: day separators (`day_today`, `day_yesterday`) added to every pack by Claude. Least sure:
  lep, grt, trp, kha, sat, mni, brx, tcy, gn. `day_yesterday` in hi/pa/ur says "past" on purpose, because
  the plain word also means tomorrow. Month and weekday names come from `chrono`'s locales.
- 2026-12-24: options for a message (`reply` to `saved_not_encrypted`) added to every pack by Claude. Least
  sure: lep, grt, trp, kha, sat, mni, brx, gn, qu, bo, ks, dv, lus. "Encrypted" is a loanword in many packs.
- 2026-12-24: new texts `hide_address`, `hide_address_warning` and `msg_password_advice` written by Claude in all packs, not yet read by a
  native speaker.
- 2026-12-24: new text `delete_identity_warning` written by Claude in all packs, not yet read by a
  native speaker.
- 2026-12-24: new word `call_direct` ("Direct": the call goes straight between the two devices) added
  to every pack by Claude. Not reviewed. `lep`, `grt` and `lus` still say "Direct".
- 2026-12-24: `edit` and `edited` (changing a message that was sent) added to every pack by Claude. Not
  reviewed. Least sure: `lep`, `grt`, `trp`, `brx`, `sat`, `mni`, `tcy`, `ks`, `dv`, `lus`, `gn`, `kha`.
- 2026-12-24: `msg_call_no_answer` and `msg_call_declined` (a call in the chat list that nobody
  answered, or that was declined) added to every pack by Claude. Not reviewed. Least sure: `lep`,
  `trp`, `brx`, `grt`, `sat`, `gn`, `kha`, `tcy`, `mni`, `dv`, `ks`.
- 2026-12-24: new texts `terms_agree`, `terms`, `privacy`, `help`, `licences`, `report`, `report_body`,
  `problem_nav` and `problem_body` written by Claude in all packs. Not reviewed. Least sure: `lep`, `trp`,
  `brx`, `grt`, `sat`, `gn`, `qu`, `kha`, `tcy`, `mni`, `dv`, `ks`, `bo`, `doi`.
- 2026-12-24: new text `notify_on` (the lasting notice while the app stays reachable in the background)
  written by Claude in all packs. Not reviewed. Least sure: the same packs.
- 2026-12-24: `not_signed` (a small mark on a message that came without its sender's signature) added to
  every pack by Claude. Not reviewed. Least sure: `lep`, `grt`, `trp`, `brx`, `sat`, `mni`, `bo`, `gn`, `ks`,
  `dv`, `lus`, `kha`, `rw`, `xh`.
- 2026-12-24: new texts `rename`, `remove_contact` and `remove_contact_body` (the menu of a chat) written by
  Claude in all packs. Not reviewed. Least sure: `lep`, `trp`, `brx`, `grt`, `sat`, `gn`, `qu`, `kha`, `tcy`,
  `mni`, `dv`, `ks`, `bo`, `lus`.
- 2026-12-24: new text `msg_own_invitation` written by Claude in all packs. Not reviewed. Least sure: the
  same packs.
- 2026-12-24: new word `unblock` written by Claude in all packs. Not reviewed. Least sure: the same packs. The
  texts of the old contacts form (`contacts_help_*`, `toggle`) are gone.
- 2026-12-24: `first_start_note` (under the app's icon while the first start after an install or update
  gets ready) added to every pack by Claude. Not reviewed. Least sure: the same packs, and `brx`, `tcy`, `qu`.
- 2026-12-24: new text `update_ready` (Linux: a newer version can be downloaded) written by Claude in all
  packs. Not reviewed. Least sure: the same packs.
- 2026-12-24: `call_not_heard` (in a call without the microphone permission) added to every pack by Claude.
  Not reviewed. Least sure: the same packs, and `brx`, `tcy`, `qu`.
- 2026-12-25: `msg_no_app_for_file` (no app can open a received file) added to every pack by Claude. Not
  reviewed. Least sure: the same packs, and `brx`, `tcy`, `qu`. `fmt_error_detail` is gone: technical English no
  longer follows an error.
- 2026-12-24: the texts about getting an account back were added to every pack: all `copy_*` keys,
  `not_signed_why` and `msg_not_a_copy` (41 texts, unread by native speakers). They must stay easy to
  read and never say "private key" or "algorithm". The older texts about a keystore backup are gone.
  Least sure: `lep`, `trp`, `sat`, `mni`, `grt`, `kha`, `gn`, `qu`, `tcy`, `brx`, `ks`, `dv`, `bo`.
- 2026-12-24: `advanced` was added, and the first sentence of `hint_create` no longer names the algorithm
  (unread by native speakers).
- 2026-12-24: the texts for asking somebody for the old messages of a chat (`old_*`, `msg_old_waiting`) were
  added to every pack by Claude. Not read by native speakers. Check `old_send_body` first: it warns that
  somebody else could be asking. Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-25: `only_chat` and `only_chat_line` ("Show only this chat") added to every pack by Claude. Not read
  by native speakers. Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-25: `filter_all`, `filter_unread`, `your_turn`, `no_reply_needed`, `unread_empty`, `your_turn_empty` and
  `your_turn_empty_body` (which chats the list shows) added to every pack by Claude. Not read by native speakers.
  `filter_all` and `filter_unread` speak of chats, so their gender and number follow the pack's word for a chat.
  Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-25: `delete_not_arrived` and `delete_arrived` (what the other person sees after a deletion) added to
  every pack by Claude. Not read by native speakers. `{name}` is a person of unknown gender. Check that the
  first one promises only what it says: gone without a trace, because it never arrived.
  Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-25: the eight texts of "Live" (`live_*`, `msg_live_hidden`) added to every pack by Claude. Not read by
  native speakers. "Live" stays in Latin letters as the name of the function. `{name}` is a person of unknown gender.
  `live_talk` means: keep the button pressed while speaking.
- 2026-12-25: `live_speaks` and `live_declined` added to every pack by Claude, not read by native
  speakers. `live_declined` is said when the other person did not accept, without naming a reason. Verb forms may show
  a gender in Amharic, Hausa, Kashmiri, Khasi, Maltese, Sindhi and Somali. Weakest: Lepcha, Garo, Kokborok, Bodo, Quechua.
  Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-25: the last sentences of `delete_not_arrived` and `old_ask_body` were rewritten in every pack by Claude,
  because the old ones promised too much. Not read by native speakers. The first says what the other person sees if the
  message is already on its way, in the words of `msg_preview_deleted`. The second: messages deleted only for oneself
  come back only after the app was installed again.
  Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-27: `forward` (on a button: pass this message on) and `forwarded` (a short notice: that was done) added to
  every pack by Claude. Not read by native speakers. Check that the word is the usual one for messages in chat apps.
  Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-27: `send_to` (title above a list of people), `go_on` (button to the next step) and `text_sent` (a short
  notice) added to every pack by Claude. Not read by native speakers.
  Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- Open for GhalBol: native-speaker review of every pack (priority list at the top); hub, chat and
  settings screens have not been checked on screen in other languages (only the first screen was);
  the Android first-launch shader screen stays English.
- 2027-01-02: the website's new home page (`sites/ghalbol/translations/`, 56 texts from `hero_title` to
  `reach_cta`) written by Claude in all 110 packs. Not read by native speakers. In `bo`, `brx`, `dv`, `gn`,
  `kha`, `ks`, `lus`, `mni`, `qu`, `sat`, `tcy`, `trp` and `doi` the longer sentences, above all the exact
  statements about what the server sees, stay in English on purpose: a wrong word there would be a wrong promise.
  Least sure of the translated ones: `bho`, `awa`, `mag`, `hne`, `raj`, `mai`, `kok`, `sa`, `xh`, `yo`, `so`.
  Check `do_record`, `do_calls` and `do_address` first.

### zh, zh-Hant, ja, ko
- IP and QR left in Latin (zh uses 二维码). zh: 屏蔽 (block), 投递 (delivery), 身份. zh-Hant: 遞送, 擴音, 輕觸 — check; Taiwan wording also read by Cantonese.
- ja: identity = アイデンティティ (long; 身元/アカウント alternatives); 配信; statuses 対応可能/取り込み中/離席中.
- ko: 신원, 전달, 차단; msg_peer_busy = "on a call"; P2P in Latin.
### es, fr, pt, pt-BR
- es: Ajustes; Bloquear (lock) vs Bloquear contacto (block); almacén de claves; Buzón de entrega; Colgar.
- fr: Discussion, Réglages, Remise (Delivery — maybe Distribution/Messagerie), coffre de clés, Couper/Réactiver le micro.
- pt (PT): Aderir for Join (or Entrar?); "Eu" for You; no Khaynjo pt-PT reference.
- pt-BR: keeps backup/log/namespace loanwords; Atender for Accept.
### de, it, nl, ro
- de: Sie; WLAN; Schlüsselspeicher; Stumm / Ton an.
- it: Blocca contatto vs Blocca (lock); archivio chiavi; Unisciti / Connessione…; Chiudi for End call.
- nl: wifi; sleutelopslag; Spraakoproep; "Blokkering wisselen", "Deelgenomen: {key}".
- ro: Blochează contactul; "Copie de rezervă" long on tabs; depozit de chei; Descărcări folder name.
### pl, cs, sk, hu
- pl: Skrzynka doręczeń / Doręczanie; magazyn kluczy; "Szyfrowanie end-to-end"; Zaraz wracam.
- cs: úložiště klíčů; Schránka doručování; Koncově šifrováno.
- sk: "v poradí" for queue; Denník aplikácie; Koncovo šifrované.
- hu: Ön form; Névjegyek (contacts) vs Névjegy (about) clash; Feloldás; brand case endings (GhalBolban…).
### hy, sv, no, da
- hy: name case suffixes {name}-ը; Դուրս գալ vs Khaynjo Ելք; Armenian full stop.
- sv: totalsträckskrypterad; publik nyckel; Säkerhetskopia (Khaynjo: Säkerhetskopiering); Hämtade filer.
- no: anrop; Blokker/opphev; Nedlastinger.
- da: adgangskode; Hent; Overførsler folder name; end-to-end-krypteret.
### sr, hr, bs, sl, mk
- Khaynjo sr "Бацкуп" is wrong (Khaynjo fix for its owner) — GhalBol uses Резервна копија.
- bs derived from hr — check for Croatian-only words; sr converted from Latin draft — check for hr/bs wording; Разговор vs Ћаскање.
- sl: Sporočilnik (coinage) for Messenger; Stanje for status. mk: Гласник; "Исклучи звук" long for call bar.
### tr, az, kk, uz
- tr: İletim / İletim deposu; Sesi kapat; Müsait.
- az: şəxsiyyət for identity (unsure); GhalBol-u hyphen suffixes.
- kk: идентификатор (loan); Уақытша жоқ.
- uz: ʻ U+02BB; identifikator; Aloqada / Joyida yoʻq.
### so, rw, mg (no seed, no Khaynjo reference — written from scratch)
- so: "Fur" for both open and unlock; coined "Magac-meeleed" (namespace).
- rw: first-person statuses (Ndahari…) may read oddly beside a contact; coined namespace term.
- mg: "lakile ampahibemaso" for public key; coined namespace term.
### ps, fa, ar, he
- ps: no seed; loanword/native mix; قلف for Lock (Khaynjo's تاالشي looks wrong — Khaynjo issue); keystore/namespace/mailbox terms unsure.
- fa: گذرواژه (vs رمز عبور); پرونده; Iran Persian (Dari may differ).
- ar: مخزن المفاتيح; صندوق التسليم; TTL wording; غير موجود for Away.
- he: plural instructions, אתם; מתקשר/ת; פתח for Unlock (ביטול נעילה clearer?).
### ru, uk, be, bg
- Identity = профиль/профіль/профил; masculine default statuses; "Вызов: {name}…".
- ru: Хранилище доставки, почтовый ящик (literal). uk: застосунок. be: відарыс, далучэнне (attachment == joining word), Мэсэнджар.
- bg: линк, ви търси, Затвори, Набиране…
### hi, mr, ne, mai
- hi: loanwords चैट/पासवर्ड/बैकअप; प्रदर्शित नाम (formal); निर्यात/आयात vs एक्सपोर्ट.
- mr: की for key; दिसणारे नाव.
- ne: खोल्नुहोस् for unlock (many apps say अनलक); सेभ; च्याट.
- mai: honorific imperatives; long "देखाइ देबए बला नाम"; reviewer from Darbhanga/Madhubani.
### my, id, ms, fil
- my: coined ကီးသိမ်းဖိုင် (keystore), ဆဋ္ဌဒသမ (hex); Khaynjo Unlock အဖွင့်ချိတ်ပါ looked odd.
- id: keystore/Namespace/Speaker/log/end-to-end kept English.
- ms: Malaysian; Khaynjo "belakang" for Back is wrong (Khaynjo issue).
- fil: Taglish, but the 12% "still English" limit pushed some terms to Tagalog (Pribadong key, Tawag) — natural Filipino apps use more English; maybe relax the limit for fil.
### el, sq, mt, ka
- el: κωδικός; θυρίδα; "Ο/Η {name} σας καλεί".
- sq: Kyç, Dil, Hiq zërin, Kopje rezervë in short tab.
- mt: password/backup/chat kept English (everyday Maltese); Iftaħ = Unlock = Open clash.
- ka: იდენტობა vs ვინაობა; long Away chip "არ ვარ ადგილზე".
### ig, zu, xh, af (no seed/Khaynjo)
- af: Klets/Kletse; Toepassingslog.
- zu: long encryption banner wording; Downloads "ku-Okulandiwe".
- xh: least sure; Bhloka/iphasiwedi loans.
- ig: no tone marks; ọkpụkpọ (invitation) / Kpọọ (Invite tab) to avoid clash with oku (call).
- all Bantu: i-biometric replaced by the word for a fingerprint on 2026-12-28.
### sw, am, ha, yo
- sw: Anwani, Gumzo, nakala rudufu; statuses Nipo/Nina shughuli/Sipo.
- am: masculine "{name} እየደወለ ነው".
- ha: masculine second person throughout — owner decision on default.
- yo: full tone marks need proofreading; Khaynjo yo pack lacks tone marks (Khaynjo issue).
### bho, awa, mag, hne
- Unlock = अनलॉक in all (Khaynjo uses खोलीं/खोलौ which clashes with Open).
- awa: verb endings may be too eastern. mag: नञ vs न. hne: past forms; व्यस्त for Busy.
### eu, gl, ht, qu, gn (no seed/Khaynjo)
- eu: fixed "{name}-ri" case ending → "Deitzen · {name}…"; check Aldatu blokeoa, Bidalketa-biltegia.
- gl: RAG norm; Alternar bloqueo, Unirse.
- ht: Antre for Join; Paramèt.
- qu: many coined terms (pakasqa simi, runa kay…) — needs native review most.
- gn: coined key/identity/backup terms; first-person statuses.
### raj, kha, grt, lep — LOW CONFIDENCE for kha/grt, lep needs full native rewrite
- raj: Marwari-leaning; QR in Latin; न्यूतो.
- kha: Back = Phai (Khaynjo "Badien" may mean "after" — Khaynjo issue?); Pynkhang (block) close to Khang (lock).
- grt: "invitation" left English; loan mix.
- lep: low confidence, needs native rewrite before release.
### vi, th, lo, km
- vi: Chuyển tin / Kho chuyển tin; kho khóa; Loa ngoài.
- th: คีย์ (not กุญแจ); loanwords วิดีโอคอล, ไบโอเมตริก.
- lo: ກະແຈ; loan ແຊັດ, ໂຮສ.
- km: Speaker ឧបករណ៍បំពងសំឡេង may be too wide for a button.
### gu, pa, ur, sd
- gu: સાર્વજનિક/ખાનગી કી; દેખાતું નામ. pa: masculine "{name} ਕਾਲ ਕਰ ਰਿਹਾ ਹੈ". ur: respectful plural. sd: آواز ڪال vs وائيس ڪال; masculine verbs.
- Brand now in Latin "GhalBol" (old seeds transliterated it).
### ky, tg, tk, mn
- ky: маек, инсандык; Ордунда жок.
- tg: Пӯшидан/Кушодан (Khaynjo) also mean close/open — "Қулф кардан" clearer?
- tk: Ätiýaçlyk nusga (Khaynjo "Uptiýaçlyk" looks misspelled — Khaynjo issue).
- mn: Блоклох (Хаах = close); Холдсон.
### ks, doi, kok, sa
- ks: gender/number agreement and vowel marks.
- doi: future/continuous forms, ह् spellings.
- kok: अनलॉक करात (Khaynjo उगडात = Open clash).
- sa: coined कुञ्चिका, सञ्चिका, आह्वानम्, अवारोपयतु; निर्गच्छतु for Log out.
### bn, as, or, trp — trp needs full native review
- bn: মেসেজ vs বার্তা; পরিচিতি. as: ভইচ/ভিডিঅ' spellings, শাৰী. or: ଧାଡ଼ି, ଉଠାନ୍ତୁ.
- trp: weakest pack, rewritten in Bengali script; Khaynjo trp has letter-by-letter transliterations (বাচকুপ, পাসুওরদ) — Khaynjo issue.
### fi, is, et, lt (no seed/Khaynjo)
- fi: Toimitus*; "GhalBol -sovellus" to avoid case endings.
- is: dreifilykill; Upptekin(n); Opna for unlock.
- et: long hex label "(kuueteistkümnendsüsteemis)".
- lt: feminine "GhalBol išjungta" (implied programa).
### lv, ga, cy, ca (no seed/Khaynjo)
- lv: nosaukumvieta; "Zvana kontaktam {name}…".
- ga: Irish mutations next to GhalBol/{name} need native eye.
- cy: Lawrlwythiadau; "e" for seconds.
- ca: Softcatalà style; "Espai usat:" (checker refused "Quota:" which is valid Catalan — checker too strict).
### te, kn, tcy, ml — tcy needs most review
- te: కాంటాక్ట్ vs పరిచయం. kn: ಸಂಪರ್ಕ = contact & connection; ನಿರ್ಬಂಧಿಸಿ vs ಬ್ಲಾಕ್.
- tcy: many uncertain forms; Khaynjo tcy uneven.
- ml: ഐഡന്റിറ്റി vs തിരിച്ചറിയൽ; ക്യൂവിൽ.
### ta, si, dv, bo
- ta: அழைப்பு (call) vs அழைப்பிதழ் (invitation); many loans.
- si: Khaynjo si looks machine-made (අනලොක්, පැහැදිලියි) — Khaynjo issue.
- dv: ޕާސްވަރޑް spelling (Khaynjo); loans.
- bo: coined terms; shad/tsheg handling; terse statuses.
### mni, sat, brx, lus — sat needs most review
- mni: loans in Meetei Mayek; ꯊꯤꯡ verb shared by lock/mute/camera off.
- sat: approximate grammar; long password phrase; transliterated keys.
- brx: uncertain verbs/status words. lus: Khap / Hlih.
### Large files — all packs
- `file_waiting`, `file_no_direct`, `file_paused`, `pause`, `resume`, `cancel` were added together on 2026-12-24 and have had no native review. Check first that `resume` reads as "continue the transfer" and `cancel` as "give it up", not as "close this menu".
### Battery saving — all packs
- `background_title`, `background_limited`, `background_maker`, `background_free`, `background_open` were added together on 2026-12-25 and have had no native review. Check first that "use the battery without limits" matches the words of Android's own battery page in that language ("Unrestricted"), and that "run in the background" is understood.
### Search and muted chats — all packs
- `search_chats`, `mute_messages`, `unmute_messages`, `mute_hours`, `mute_week`, `mute_always` were added together on 2026-12-27 and have had no native review. Check first that "mute" is about the sound of notices, not the microphone (`mute` is the microphone in a call), and that `mute_always` reads as "until I change it". lep keeps English words for the times; brx, grt, kha, sat, trp and mni need review most.
### Sharing the QR picture — all packs
- `copy_qr_picture`, `save_qr_picture` and `msg_qr_picture_copied` were added together on 2026-12-27, built from the words the packs already had for the QR picture, for copying and for saving. No native review. `share` ("Share invitation") is now shown, as a button and as the title of Android's share menu. Least sure: lep, grt, trp, kha, sat, mni, brx, gn, qu, bo, ks, dv, lus.
### Fingerprint — all packs
- `unlock_with_biometrics`, `disable_biometric_unlock` and `biometric_body` were written anew on 2026-12-28, with the everyday word for a fingerprint instead of "biometrics". No native review. Check first that `unlock_with_biometrics` works as a title and as a button, and that the last sentence of `biometric_body` says that the password keeps working too. Least sure: lep, grt, trp, kha, sat, mni, brx, gn, qu, bo, ks, dv, lus.
- 2026-12-28: `fresh_body` (on **Forgot password?**, before a new account is started: the old one stays on this
  device, and its password opens it again) added to every pack by Claude. Not read by native speakers. The second
  sentence means the password of the OLD account. `copy_none_title`, `copy_none_body`, `copy_go_back` and
  `forgot_reinstall` are gone. Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-28: `update_there` (Android: Google Play has a newer version, whose number it does not say) added to
  every pack: the words of `update_ready` without the number, so what holds for that text holds for this one.
- 2026-12-28: "identity" became each language's own word for "account" in `hint_unlock_long`, `delete_identity`,
  `delete_identity_warning`, `err_identity`, `msg_key_other_identity`, `msg_identity_deleted` and
  `msg_reveal_key_warning`, and the names of the regions on the language page (`region_world` to
  `region_americas`) were added, by Claude in all packs. Not reviewed. Least sure: `lep`, `grt`, `trp`, `kha`,
  `sat`, `mni`, `brx`, `tcy`, `gn`, `qu`, `ks`, `dv`, `lus`.
- 2026-12-28: `copy_or_new`, `old_delete`, `old_delete_body`, `copy_delete_waits` and `copy_delete_done` (starting fresh after
  a reinstall, and deleting the old account with its copy at Google) added to every pack by Claude. Not read by native
  speakers. Check `old_delete_body` first: it is the only question before the deletion. Then `copy_delete_waits`: it asks
  to KEEP the app until the phone's next backup. Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-28: the file without a password (`key_file`, `key_file_body`, `key_file_who`, `key_file_know`, `key_save`,
  `key_file_found`, `key_opens`, `key_no_copy`, and the second half of `fresh_body`) added to every pack by Claude;
  `copy_file` is now "A file with a password", and `copy_advice` and `copy_settings_note` changed with it. The texts of
  the recovery code, which no released version had, are gone. Not read by native speakers. Check `key_file_who` first: it
  must say that anyone who has the file can open the account. Then `key_file` and `copy_file`, which must read as a pair:
  without and with a password. Least sure: lep, grt, trp, sat, mni, brx, gn, qu, kha, lus, tcy, dv, bo, ks.
- 2026-12-28: `call_ringing`, `call_in_other` and `call_unreachable` (the call screen while dialing and after a call
  nobody took) added to every pack by Claude. Not read by native speakers. Check first that `call_ringing` says that
  the OTHER device rings, not that a call comes in. Least sure: lep, grt, trp, brx, sat, mni, gn, kha, qu, tcy, dv,
  ks, bo, lus.
- 2026-12-28: `contacts_export`, `contacts_import`, `contacts_export_body`, `contacts_saved`, `contacts_import_body`,
  `contacts_open_body`, `contacts_done`, `contacts_new_person`, `contacts_first` and `msg_not_contacts_file` (contacts for
  a new account) added to every pack by Claude. Not read by native speakers. Check first `contacts_export_body`: the file
  holds NO messages and nothing that opens the account. Then `contacts_new_person`: old contacts see a NEW person.
  Least sure: lep, grt, trp, brx, sat, mni, gn, qu, kha, lus, tcy, dv, ks, bo.
- 2026-12-28: `contacts_plain_body` and `contacts_locked_body` added to every pack by Claude for the choice between two
  files, and "private key" put in place of "recovery code" in `contacts_locked_body`, `contacts_open_body` and
  `contacts_first`. Not read by native speakers. Check first `contacts_plain_body`: ANYONE who has the file can see the
  contacts. Least sure: lep, grt, trp, brx, sat, mni, gn, qu, kha, lus, tcy, dv, ks, bo.
### When to ask for the password — all packs
- `ask_password_title`, `ask_away`, `ask_start`, `ask_start_body`, `ask_never`, `ask_never_body`, `ask_password_note` and `ask_no_place` were added together on 2026-12-28. No native review. Check first `ask_never_body`: it must say plainly that whoever can use the unlocked device can open the chats. `ask_password_note` names the buttons `lock`, `log_out` and `only_chat` exactly as the pack has them; change both together. Least sure: lep, grt, trp, kha, sat, mni, brx, gn, qu, bo, ks, dv, lus.
### Spoken steps of a call — all packs
- `call_say_server` and `call_say_hidden_route` were added together on 2026-12-28 and have had no native review. They are never on the screen: a voice speaks them while a call is being connected. Check first that they sound natural when spoken, and that "hidden route" does not sound like something forbidden. `call_voice` is the switch in Settings that turns the voice off; check that it is not mistaken for voice notes. Least sure: lep, grt, trp, brx, sat, mni, gn, kha, qu, tcy, dv, ks, bo, lus.
### Missed call — all packs
- `notify_missed_call` was added on 2026-12-28, made from `msg_call_missed_voice` without the word for voice. No native review.
### Several accounts with one password — all packs
- `accounts_choose`, `account_used` and `other_account` were added on 2026-12-28. No native review. Least sure: lep, grt, trp, brx, sat, mni, gn, qu, kha, lus, tcy, dv, ks, bo.
### The message that goes with an invitation — all packs
- `invite_hello`, `invite_hello_name` and `invite_words` were added together on 2026-12-30 and have had no native review. They are sent to another person, often one who does not know GhalBol, with the link on the line below. Check first that they sound like a friend writing, not like advertising, that `invite_hello_name` fits a person of any gender, and that `invite_words` says "private" as in "only between us", not "personal property" or "secret". Least sure: lep, grt, trp, brx, sat, mni, gn, qu, kha, lus, tcy, dv, ks, bo, sa.
### Which way a call goes — all packs
- 2026-12-30: new texts `call_by_server`, `call_by_hidden_route` and their explanations `call_direct_about`,
  `call_by_server_about`, `call_by_hidden_route_about` written by Claude in all packs, close to the words of
  `hide_address_warning` and `call_say_hidden_route`. Not reviewed. Least sure: lep, grt, trp, brx, sat, mni, gn, qu, kha, lus, tcy, dv, ks, bo, sa.
- 2026-12-31: `call_no_speaker` and `call_no_microphone` repeat `msg_no_speaker` and `msg_no_microphone` of each pack, and
  `msg_call_no_sound` uses its `sound_none`. Put together by a program, not read by a native speaker.
### Share contact — all packs
- 2026-12-31: `share_contact`, `share_contact_body` and `other_app` were added to every pack by Claude. No native review. Check first `share_contact_body`: whoever has the link can write to the CONTACT, not to the sender. Then that `share_contact` means passing somebody's contact on, and that `other_app` reads well as a button ("Another app…"). Least sure: lep, grt, trp, brx, sat, mni, gn, qu, kha, lus, tcy, dv, ks, bo.
- 2027-01-01: `was_off` and `was_off_body` (the app was not running for a while) and `ask_arrives` (messages and calls arrive even before the password is entered) added to every pack by Claude. Not
  reviewed. Least sure: `lep`, `trp`, `brx`, `grt`, `sat`, `gn`, `qu`, `kha`, `tcy`, `mni`, `dv`, `ks`, `bo`, `doi`.
### Blocking a stolen account — all packs
- 2027-01-02: `account_block`, `account_block_body`, `msg_account_blocked` and `account_blocked_contact` were added to every pack by Claude. No native review. Check first `account_block_body`: it must say plainly that this can't be undone and that it blocks one's OWN account. Then `account_blocked_contact`, which is sent to other people: "ask this person in another way" means not in this chat. Least sure: lep, grt, trp, brx, sat, mni, gn, qu, kha, lus, tcy, dv, ks, bo, sa.
### Categories of contacts — all packs
- 2027-01-02: `categories`, `categories_body`, `new_category`, `category_remove_body` and `category_exists` were added to every pack by Claude. No native review. Check first that the word cannot be read as a group chat, and that `category_remove_body` says that the contacts stay. Least sure: lep, grt, trp, brx, sat, mni, kha, lus, gn, qu, tcy, dv, ks, bo, sa.
### Updating from inside the app — all packs
- 2027-01-02: `update_now`, `update_restart` (both are buttons), `update_after_call`, `update_failed` and `update_by_itself` (a switch in Settings) were added to every pack by Claude. No native review. Check first that `update_restart` means starting the app again, not the phone. Least sure: lep, grt, trp, brx, sat, mni, gn, qu, kha, lus, tcy, dv, ks, bo.
