# Dropped: paid services and storage on our servers

**Decided 2026-12-24 by the project owner. Do not build or promise any of this.**

Earlier versions of this file planned a paid backup of chats on Ghal Bol servers with its own
payments ("Tier 3"), a server that stores large files for contacts who are offline ("Tier 2"), and
plans where customers rent their own server. All of it is dropped. None of it was ever built, in the
app or in the servers.

**Why:** our servers do their present job well and should keep doing only that. They need not keep
anything for a backup.

**What our servers do, and nothing more:**

- `ghalbol_coord`: says who is reachable and passes calls through when devices cannot connect directly.
- `ghalbol_delivery`: holds an encrypted message until it is delivered, within a time and size limit.

**What follows from it:**

- Ghal Bol is free. There is nothing to buy, subscribe to or cancel.
- A backup goes to the user's own cloud or into a file they keep, never to our servers.
- A file too large for the mailbox goes straight between two devices that are online together
  ([ATTACHMENTS_PLAN.md](ATTACHMENTS_PLAN.md)). No server keeps it for later.
