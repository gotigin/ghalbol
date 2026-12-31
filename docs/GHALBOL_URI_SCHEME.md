# GhalBol connect invites (URI scheme)

**Format 3 (current emit)** — backward-compatible parse of format 2.

- HTTPS: `https://ghalbol.com/connect/<identity>` — optional `?alias=…` (global alias hint)
- App link: `ghalbol://connect/<identity>` — optional `?alias=…`

`<identity>` is the contact **identity wire** per [MULTI_ALGO.md](MULTI_ALGO.md):

- **Implicit `secp256k1`**: bare 66-char compressed public key hex (no `algorithm:` prefix).
- Other algorithms: `algorithm:hex` in the path segment; `:` is percent-encoded in URLs (`ed25519%3A…`).

Coordination server URL is configured per device (env / native preferences), not in the invite URI.

**Wire map (v3):** `ghalbol.share: "ghalbol_connect_v1"`, `format_version: 3`, `identity_wire` (full wire), optional `global_alias` (peer-chosen display name on the wire; not unique). The person can leave it out on the Invite page.

**Wire map (v2):** `format_version: 2`, `public_key_hex` holds the identity wire; optional `peer_alias`.

**A contact passed on** (**Share contact**) is the same link with the contact's identity and the name that the sender chose. Nothing in it says who passed it on, and it is not signed: the name is a suggestion, the key is what counts. It names a contact that has no name yet, and never replaces one that the person gave.

**Local alias:** device-specific `display_alias` in the encrypted contacts only — never authoritative on coord or delivery server. See [IDENTITY.md](IDENTITY.md).

**Implementation:** `ghalbol_core/src/connect_invite_v1.rs` encodes, decodes, and verifies. The app calls `host`.

**Web handoff (no app):** static pages at `https://ghalbol.com/connect/…` — [WEB_SITE.md](WEB_SITE.md).
