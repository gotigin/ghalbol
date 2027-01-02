# Documentation

Canonical index — read [DESIGN.md](DESIGN.md) before changing P2P, acks, invites, or persistence.

Connectivity: [TRANSPORT.md](TRANSPORT.md) § **Connectivity lifecycle**, § **Network truth**, § **Asymmetric LAN↔WAN mux recovery**. Coord: [COORDINATION_SERVER.md](COORDINATION_SERVER.md). UI shell: [MAKEPAD_UI.md](MAKEPAD_UI.md).

| Document | Contents |
|----------|----------|
| [GHALBOL_BRAND.md](GHALBOL_BRAND.md) | Names: Gotigin trademark, company, GhalBol brand, messenger product |
| [STORY.md](STORY.md) | What the messenger is, in product language |
| [legal/README.md](legal/README.md) | Public privacy, terms, support, deletion, about URLs |
| [PUBLISH_PLAY_STORE.md](PUBLISH_PLAY_STORE.md) | Play AAB, upload key, version code 11 |
| [PUBLISH_WINDOWS_STORE.md](PUBLISH_WINDOWS_STORE.md) | Windows MSI sideload and Microsoft Store MSIX |
| [PUBLISH_LINUX.md](PUBLISH_LINUX.md) | Linux packages, where they are published, and which stores are closed to us |
| [MAC_PLAN.md](MAC_PLAN.md) | GhalBol for the Mac: state, how to build and test it, ways to publish it, what is left. Not published |
| [MAC_TRY.md](MAC_TRY.md) | Steps for trying GhalBol on a real Mac |
| [MAC_STORE_LISTING.md](MAC_STORE_LISTING.md) | Texts for the page in the Mac App Store. Draft |
| [IPHONE_PLAN.md](IPHONE_PLAN.md) | GhalBol for iPhone: what is written, what is different and why, what is missing, the tests on a real iPhone. Not published |
| [DATA_SAFETY.md](DATA_SAFETY.md) | Play Data safety answers |
| [DESIGN.md](DESIGN.md) | **Canonical** layers, truthful ticks, room open/close, transcripts, trust, process |
| [MAKEPAD_UI.md](MAKEPAD_UI.md) | Makepad 2 shell (`ghalbol_app`); palette, intent→face, hub peers, scrolling, `host` |
| [TRANSPORT.md](TRANSPORT.md) | Calls (native connect) + delivery text policy; network truth; bridge/CGNAT |
| [REACHABILITY_PLAN.md](REACHABILITY_PLAN.md) | Other ways to the same servers when they are blocked |
| [GHALBOL_CONNECT_V1.md](GHALBOL_CONNECT_V1.md) | Call transport wire (mDNS + Noise + mux + coord bridge) |
| [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md) | Call-signaling / native mux wire; text product path is delivery |
| [GHALBOL_URI_SCHEME.md](GHALBOL_URI_SCHEME.md) | Connect invites: `ghalbol.com`, `ghalbol://` |
| [GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md) | Text mailbox design (`ghalbol_delivery`) |
| [GHALBOL_DELIVERY_WIRE_V1.md](GHALBOL_DELIVERY_WIRE_V1.md) | Delivery HTTP/WebSocket wire |
| [COORDINATION_SERVER.md](COORDINATION_SERVER.md) | Run/test `ghalbol_coord`, local/prod, troubleshooting |
| [SERVERS_AND_DNS.md](SERVERS_AND_DNS.md) | Plain guide: which servers run where, DNS records, how to run locally |
| [ACCOUNT_COPY.md](ACCOUNT_COPY.md) | Copies of the account: Google backup, account file, format |
| [ACCOUNT_BLOCK.md](ACCOUNT_BLOCK.md) | Blocking a stolen account for good: signed text, servers, app, contacts |
| [WRITE_TO_US.md](WRITE_TO_US.md) | Feedback, complaints and the app log: what is sent, how, and how we read it |
| [IDENTITY.md](IDENTITY.md) | Local identity (`secp256k1`, `ed25519`, `ecdsa-p256`) |
| [MULTI_ALGO.md](MULTI_ALGO.md) | Multi-algorithm identity wire |
| [GHALBOL_VOICE_V1.md](GHALBOL_VOICE_V1.md) | Call signaling (`ghalbol_call_v1`) |
| [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md) | Native voice engine (shipping) |
| [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md) | Native video engine (shipping) |
| [VOICE_MESSAGES_PLAN.md](VOICE_MESSAGES_PLAN.md) | Async voice notes over DM (shipping) |
| [ATTACHMENTS_PLAN.md](ATTACHMENTS_PLAN.md) | File attachments (shipping) |
| [AVAILABILITY_STATUS.md](AVAILABILITY_STATUS.md) | Availability status (user-chosen text, not presence) |
| [chat_history_pagination.md](chat_history_pagination.md) | Transcript windowing |
| [change_password_flow.md](change_password_flow.md) | Password change |
| [PRODUCTION_RELEASE.md](PRODUCTION_RELEASE.md) | Release / Play / desktop packaging |
| [WEB_SITE.md](WEB_SITE.md) | ghalbol.com hosting |
| [ANDROID_APP_LINKS.md](ANDROID_APP_LINKS.md) | App Links verification |
| [PLAY_STORE_LISTING.md](PLAY_STORE_LISTING.md) | Store copy |
| [APP_STORE_LISTING.md](APP_STORE_LISTING.md) | Store copy for the iPhone (draft), privacy answers, notes for the review |
| [APPLE_STEPS.md](APPLE_STEPS.md) | iPhone and Mac: what the owner does after Apple has accepted the company, in order |
| [PRIVACY_POLICY.md](PRIVACY_POLICY.md) | Privacy policy |
| [PREMIUM_SERVICES.md](PREMIUM_SERVICES.md) | Dropped: paid backup, payments and file storage on our servers |
| [env/README.md](../env/README.md) | Coord/delivery env files |

## Scripting

No Python. Tooling, gates, previews, packaging and smoke tests are bash (`awk`, `sed`,
`jq`, `curl`, `patch`, …), a small Rust binary under `tools/` (`tools/serve-dir`
serves local previews) or the Node the web tooling
already ships. Cursor rule: `.cursor/rules/no-python-scripts.mdc`.
