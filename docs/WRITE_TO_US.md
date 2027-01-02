# Write to us: feedback, complaints and the app log

Settings → **Write to us** takes problems, ideas and complaints inside the app. **Report** in a chat's menu uses the same page for a complaint about that person, and "GhalBol had a problem" uses it after a failure. Code: `ghalbol_core::write_to_us`, `ghalbol_core::log_clean`, `apps/ghalbol/src/app_write.rs`; the reader is `tools/letters`.

## Rules

- **Nothing goes out without a tap on Send.** The log is off until the person switches it on for this one letter. There is no automatic report and no setting for one.
- **The person can read all of it first.** "See what is sent" shows the letter word for word (`write_to_us::compose`). The log in it is a copy from the moment it was added, so what goes out is what was shown.
- **We don't learn who wrote.** The letter is sent with a key made for this one letter. Two letters of one person can't be told to belong together. The mailbox server sees the internet address of the connection, as for every connection, and does not log it, except that nginx can note the address of a connection that failed in its error log. For an answer the person writes how to reach them.

## What is in a letter

| Part | When |
| --- | --- |
| What the person wrote (up to 20,000 characters) | always, except after a failure, where it may be empty |
| Version of GhalBol, system, on Android its SDK number, processor type | always |
| Public key of the other person | only from **Report** |
| Version, system and place in the program where the app failed (`problem_note`) | only from "GhalBol had a problem" |
| App log, newest first, at most 100 KB | only if switched on |

## The log

The app keeps its newest 3,000 lines in memory only; they are gone when it stops. The lines are written without texts, names and keys. Before anybody sees or sends them, `log_clean` also takes out whatever an error message could carry along: internet addresses, web addresses and invitations, file paths, mail addresses, names of devices on the network, quoted words, words in any script but the Latin one, lengths of texts, and every id or key. An id becomes a number that is good for this one report, so that one message can be followed through it: `enqueue msg_id=#4 … upload ok message_id=#4`. Times are how long ago something was, not the time of day. **App log** in Settings shows the same cleaned lines.

A released app cleans its raw output in the same way, because Linux (journal) and Android (logcat) keep it after the app has stopped. There the ids are numbered line by line, so nothing connects two lines. After a failure it names only the place in the program. Development builds write everything.

A new log line must still not name anybody. The cleaner is the second lock, and it can't know that a plain word is a name.

## The way

1. The app locks the letter with our public key (`OUR_KEY`) and puts it into `to_us/` in its data folder. Not even the person's own account opens it there.
2. It goes to the delivery server like a message, also through the hidden route. The server needs no change and can't read it.
3. Without a connection it waits and goes out with the next one, for at most 30 days, and at most 20 letters.
4. The mailbox keeps it until we fetch it, for at most 30 days.

## Reading the letters

```bash
cargo run --release -p ghalbol-letters            # fetches, and opens the page on this computer
cargo run --release -p ghalbol-letters -- --once  # only fetches, for a timer
```

The private key is `local/support/key.hex` (git-ignored, only on our computer). **Without it no letter can be read, and a new key needs a new version of the app**, so it must not get lost. Fetched letters lie beside it, still locked, in `new/` and `done/`. The page is reachable only from this computer, under an address with a secret in it, and shows letters as plain text: they come from strangers.

To try it all against the local servers: a development build takes `GHALBOL_SUPPORT_KEY=<public key>` in place of `OUR_KEY`, and the reader takes `--dir` and `--url ws://127.0.0.1:18870`.
