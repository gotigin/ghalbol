# Blocking a stolen account

Somebody who copied a private key has the account as much as its owner: a key can't be taken back. What the
owner can do is make the account worthless. Whoever holds the private key can block the account **for good**,
owner or thief. Nobody asks who of them it was, because a key that two people have is no proof of anything any
more. The request counts, the first one, and nothing lifts it.

Not the same as blocking a contact, which is a choice of one device and can be taken back ([DESIGN.md](DESIGN.md)
§ Contact trust).

## The signed text

```
ghalbol:account-block:v1
{at_ms}
{identity_wire, lower case}
```

signed with the account's own key, sent and stored as

```json
{ "identity_wire": "ed25519:9f1c…", "at_ms": 1798875000000, "signature_hex": "…" }
```

Every server and every app checks the signature itself. So it doesn't matter from whom it comes, and a server
can't block anybody on its own.

## What it does

| | |
| --- | --- |
| Mailbox | Doesn't let the account in and takes nothing from or for it (`forbidden`). Deletes everything else of it, see below. |
| Call server | No presence, no sign-in, no calls (403 `account blocked`). Running calls through the bridge end. |
| Devices with the account | Say so over the chats, and can't write or call. They refuse calls too, also from an old app on the same network, and end the one that is running. Chats, contacts and the private key stay readable: the key always opens what belongs to its owner. |
| Contacts | **Blocked** beside the name in Chats and Contacts, and one line in the chat, in their own language. They can't write or call any more, and nothing from the account gets in, also directly between two devices. |

**What the servers keep** is the signed text: public key, time, signature. Without it the block would end.
Everything else of the account is deleted for good, and going back to an earlier server program doesn't bring it
back:

- messages that wait for the account. Who sent them still has them in their own chat;
- messages from the account that others haven't fetched, because the thief may have written them. Only the
  notice to each contact stays until it is fetched or 30 days old. The mailbox knows it by its id and size, so
  nothing else can be kept that way;
- the records of delivered messages, from and for the account, its wake-up addresses and its presence.

The block counts from the first moment. The mailbox then deletes in small steps, so that nobody else waits, and looks
again every 30 seconds, so a restart in between leaves nothing behind (`blocked_leftovers`). A notice that was
fetched goes within an hour.

**Devices keep their chats**, those of the account and those of its contacts. The servers can't reach them, and the
owner may still need them. Deleting the account in the app removes them from that device.

**A new account** is the way on. **Contacts** in Settings saves the people into a file for it
([ACCOUNT_COPY.md](ACCOUNT_COPY.md) § Contacts for a new account). For everybody else it is a new person, and the
notice says to ask in another way for a new invitation. Otherwise a thief could send one.

## In the app

- **Settings → Block a stolen account:** what it does, the app password, a red button.
- **A chat that reaches nobody** (own or other account blocked) has no field, no call buttons and no rows for calls,
  Go live, "Get old messages back", muting or "Hide my address" in its menu. It stays readable. Another blocked
  account can't be shared as a contact either, and a notice from it no longer offers to answer.
- **First page → I have a private key:** the same button beside the key, for a device that doesn't have the account.
  The first tap says what it does, from the top of the page, the second does it. Only the servers are told from there; the contacts' apps
  learn it from the mailbox.

Without a connection the signed text is written down (`account_blocks`, sealed like the contacts) and goes out
as soon as there is one, also after a restart. Until both servers have it the page says that the app is trying.
A mailbox server that doesn't list `account.block` in its `features` is asked again later and no contact is
told before it can do it.

## How contacts learn it

1. **A message from the account**, sent before the block: a normal text with `about` of kind `account_blocked`
   ([GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md)). Its `id` is `{at_ms}.{signature, base64url}`. Versions before
   1.4.0 show the text. Sending them takes at most 30 seconds; then the block follows, told or not.
2. **From the mailbox.** The app asks every six hours, after each start, and at once about somebody new, whether
   somebody of this device is blocked. It sends only how the SHA-256 of each public key begins (`account.find`, 2 characters at first), so the
   question doesn't say whom it is about, and compares the answer itself.
3. **From an answer.** Who writes to a blocked account gets the signed text with the refusal.

All three end in the same line with the same message id, so there is one.

## Limits

- One entry per account, for good.
- No limit per internet address: many people can share one. Anyone can make accounts and block them, so the
  servers look a block up in their database by its key, and accounts of which nothing is left cost no work.
- The block can't undo what happened before: a thief has read what the account could read, and may still have it.
- Somebody who never connects again with this version doesn't hear of it from the mailbox.

There is deliberately no page for it on the website: nobody should get used to typing a private key into one.

Code: `ghalbol_core/src/account_block.rs`, `ghalbol_delivery/src/blocks.rs`, `ghalbol_coord/src/blocks.rs`,
`apps/ghalbol/src/app_account_block.rs`.
