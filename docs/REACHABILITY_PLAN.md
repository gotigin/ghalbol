# Censorship-resistant reachability

**Status:** Shipping in `ghalbol_core::reachability`. Direct HTTPS/WSS is always first. The client classifies failures and escalates to Tor SOCKS (optional WebTunnel PT) only when the failure looks like blocking. Premium / customer-cloud tiers are unrelated — the free Ghal Bol app talks to company coord and delivery.

**Canonical product split:** unchanged — see [DESIGN.md](DESIGN.md) § Goals and [TRANSPORT.md](TRANSPORT.md).

## Settled product rules

| Traffic | Design | Why |
|---------|--------|-----|
| **Text / voice notes / files** | `ghalbol_delivery` mailbox (store-and-forward) | Either peer may be offline; sender-held-only outbox cannot deliver if the sender goes offline before the recipient appears |
| **Voice / video calls** | Native connect P2P when both are live; coord **byte bridge** only when NAT needs a live pipe | Both sides are online; media should not ride a mailbox |

Do **not** redesign delivery or coord (no DHT-for-mail, no “text becomes P2P”, no introducer federations) to fight blocking.

## The problem

Production clients use company endpoints (`coord.ghalbol.com`, `delivery.ghalbol.com`). If a network **blocks those names/IPs/SNI**, the app may install but **cannot reach** the same services. The servers and protocols stay the same; the issue is **reachability**.

Normal production use on an unblocked network does **not** need Tor. The mailbox and coord remain Ghal Bol-operated Tier 1 services. Customer cloud plans are later ([PREMIUM_SERVICES.md](PREMIUM_SERVICES.md)).

## Dial order (non-negotiable)

1. **Always attempt direct** HTTPS / WSS to the baked coord / delivery URLs first.
2. **Classify** why direct failed.
3. **Only then** — and only for failure classes that mean “path is filtered / censored” — try **Tor**, preferably entered via **WebTunnel**, toward the **same** services.
4. Never start Tor/WebTunnel because the device is simply offline, or because of unrelated local/ISP misconfig that an alternate pipe cannot fix.

Blind “any error → Tor” is forbidden. Loopback, LAN, `.local` and IP-literal endpoints (dev servers, home hairpin dials) never escalate and never run the probe. “Connection refused” is **Ambiguous** (the host answered; usually it is down), not censorship.

The probe and any Tor spawn are blocking work: async callers (delivery WSS, bridge WSS) run them on the tokio blocking pool. In alternate mode coord HTTPS, delivery WSS and bridge WSS all try SOCKS first. A spawned Tor gets its own `DataDirectory`, `UseBridges 1` with WebTunnel, exits with the app (`__OwningControllerProcess`), and its log is drained continuously.

| Term | Meaning |
|------|---------|
| **Tor** | SOCKS5 path so the app can still reach coord/delivery when clearnet to our hosts is filtered |
| **WebTunnel** | Pluggable transport: Tor entry that looks like ordinary HTTPS to a front site |

### Failure classification

| Class | Examples | Try Tor + WebTunnel? |
|-------|----------|----------------------|
| **No network / offline** | No default route, ENETUNREACH, airplane mode | **No** |
| **Local / captive / DNS** | Captive portal, general internet probe fails | **No** |
| **Auth / app config** | HTTP 401, wrong credentials after TCP+TLS | **No** |
| **Likely censorship** | Our hosts fail (timeout, reset, SNI) while a neutral HTTPS probe (`connectivitycheck.gstatic.com/generate_204`) works | **Yes** |
| **Ambiguous** | Timeout without a host name in the error | Retry; escalate only after **two** failures **and** a positive internet probe |

A timeout to `*.ghalbol.com` is **not** treated as censorship until that probe has been run.

### What uses the fallback

| Path | Tor + WebTunnel fallback |
|------|---------------------------|
| Delivery (messages) | **Yes** |
| Coord (presence, call setup, bridge signaling) | **Yes** |
| Call **media** when direct P2P works | **Prefer no** |
| Call media only via coord bridge | Tor only if the bridge is otherwise unreachable **and** classification allowed the fallback |

## How a device gets a Tor path

The app looks, in order:

1. `GHALBOL_TOR_SOCKS` (`host:port`)
2. SOCKS already listening on `127.0.0.1:9050` or `9150` (system Tor, Tor Browser, Orbot)
3. A `tor` / `tor.exe` binary **next to the app** (or in `tor/` beside it), then `GHALBOL_TOR_BINARY`, then `tor` on `PATH` — the app spawns a local client-only Tor

WebTunnel (when spawning Tor): `GHALBOL_WEBTUNNEL_CLIENT` or `webtunnel-client` beside the app, plus `GHALBOL_WEBTUNNEL_BRIDGE` or a `webtunnel.bridge` file beside the app.

Desktop packaging (`scripts/pack-reachability-sidecars.sh`, run from `stage_desktop_package`) copies those sidecars when they are present on the build host. A package without them is still a complete production app: it uses company coord/delivery over clearnet. Android production builds use the same client: Orbot or another local SOCKS on 9050/9150 is enough; a stock phone without Tor still uses direct.

If classification wants the alternate path and no SOCKS or Tor binary is available, the chat chrome says Ghal Bol hosts look blocked and messages stay queued until a path exists.

Chat chrome (`host::delivery_offline_hint`) distinguishes offline, local/captive, likely blocking, and “using an alternate path.”

Host API: `reachability_status()` / `reachability_force_direct()`.

## Non-goals

- Changing invite/mailbox/call wire formats for censorship
- Requiring every user to self-host coord/delivery
- Putting call media on Tor whenever a direct path exists
- Claiming Tor alone defeats every censor
- Using Tor/WebTunnel as the **first** attempt
- Waiting on customer-cloud or premium relays for the free app to work

## Related

- [TRANSPORT.md](TRANSPORT.md) § **Censorship-resistant reachability**
- [DESIGN.md](DESIGN.md) § Goals
- [GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md)
- [COORDINATION_SERVER.md](COORDINATION_SERVER.md)
- [env/README.md](../env/README.md) § Tor / WebTunnel
