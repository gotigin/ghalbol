# Environment (`env/.env.*`) — optional developer overrides

The app's real configuration lives with the app: `apps/ghalbol/env/development.env` and
`apps/ghalbol/env/production.env`. `apps/ghalbol/build.rs` bakes one of them into the binary:
`GHALBOL_ENV` when set (the scripts set it), otherwise the Cargo profile (`--release` → production).

## Dev = local, release = production

| Build | Coord | Delivery | Data / app id |
|-------|-------|----------|---------------|
| development | `http://127.0.0.1:18865` | `ws://127.0.0.1:18870` | `com.ghalbol.debug` |
| production | `https://coord.ghalbol.com` | `wss://delivery.ghalbol.com:55003` | `com.ghalbol` |

- Development builds talk **only** to the local dev stack: `scripts/dev-servers.sh up` starts
  `ghalbol_coord` on 18865 and `ghalbol_delivery` on 18870 with data in `.dev/`
  (`down` stops them, `status` shows them).
- `build.rs` fails the bake when the env file breaks this: production must have only `https://`
  coord URLs and a `wss://` delivery URL on `*.ghalbol.com`, and none of `GHALBOL_COORD_DIAL`,
  `GHALBOL_DELIVERY_URL_LOCAL`, `GHALBOL_COORD_INSECURE_TLS`, `GHALBOL_COORD_URL`,
  `GHALBOL_COORD_BASE`; development may only use plain `http://` / `ws://` on loopback or
  RFC 1918 addresses. The rules: `ghalbol_core/src/endpoint_policy.rs`.
- At run time the app hands core its **compile-time** profile (`env!("GHALBOL_ENV")`, not a
  run-time variable). A release build ignores process-env and `env/.env.production` URL values,
  the override knobs above and stored coord settings that break the rule; core refuses a coord
  bridge `connect_url` whose host is not the coord host. A development build never uses a
  production URL from any source.
- Development builds never install login autostart, the menu entry or the `ghalbol://` handler
  (only release builds do), and the Android dev APK is its own app
  (`com.ghalbol.debug`, "Ghal Bol Dev").

### Phones, emulators and other PCs

`GHALBOL_DEV_HOST` (build time, development only, a loopback or RFC 1918 IPv4 address) replaces
`127.0.0.1` in the baked dev URLs, and is also what the dev coord hands out as its bridge
`connect_url` — use the same value for the servers and every client in a test session.

| Client | Build with | Servers |
|--------|------------|---------|
| This machine | — | `scripts/dev-servers.sh up` |
| USB phone / emulator | — (keeps 127.0.0.1) | `up`, then `adb reverse tcp:18865 tcp:18865` and `adb reverse tcp:18870 tcp:18870` (`cargo ghalbol-android-dev` runs these when a device is attached) |
| Emulator without adb reverse | `GHALBOL_DEV_HOST=10.0.2.2` | `GHALBOL_DEV_HOST=10.0.2.2 scripts/dev-servers.sh up` |
| Wi-Fi phone / other PC | `GHALBOL_DEV_HOST=<LAN IP>` | `GHALBOL_DEV_LAN=1 GHALBOL_DEV_HOST=<LAN IP> scripts/dev-servers.sh up` |

`up` prints this machine's LAN address. Never forward 18865 / 18870 on the router.

## Tor / WebTunnel reachability (optional)

When clearnet to coord/delivery looks **censored**, the client may escalate to Tor SOCKS
(after always trying direct first) — [docs/REACHABILITY_PLAN.md](../docs/REACHABILITY_PLAN.md).

| Variable | Purpose |
|----------|---------|
| `GHALBOL_TOR_SOCKS` | Existing SOCKS5 `host:port` (e.g. `127.0.0.1:9050`) |
| `GHALBOL_TOR_BINARY` | Path to `tor` to spawn if no SOCKS is up |
| `GHALBOL_WEBTUNNEL_CLIENT` | Path to WebTunnel PT client binary |
| `GHALBOL_WEBTUNNEL_BRIDGE` | Bridge line for Tor + WebTunnel |

Without those variables the app also looks for `tor` / `webtunnel-client` / `webtunnel.bridge` **next to the running binary** (and in a `tor/` folder beside it), then `tor` on `PATH`, and auto-probes `127.0.0.1:9050` and `:9150`. Offline / local network failures do **not** start Tor. A timeout is not treated as censorship until a neutral HTTPS probe succeeds.

## Override files

This folder only holds **local overrides** for desktop runs started from the workspace root.

| File | In git | Purpose |
|------|--------|---------|
| `env/.env.development.example` | Yes | Template — copy to `.env.development` |
| `env/.env.production.example` | Yes | Template — copy to `.env.production` |
| `env/.env.development` | No | Overrides for development builds run from the workspace root (endpoints must stay local) |
| `env/.env.production` | No | Non-endpoint overrides for production builds run from the workspace root |

```bash
cp env/.env.development.example env/.env.development   # then edit, e.g. GHALBOL_VERBOSE_LOG
```

At startup the app applies, highest first:

1. the process environment (`GHALBOL_VERBOSE_LOG=1 cargo run -p ghalbol_app`);
2. `env/.env.<profile>` in the **working directory**, if present;
3. the values baked from `apps/ghalbol/env/<profile>.env`.

…except that a **production** build takes `GHALBOL_COORD_URLS` / `GHALBOL_DELIVERY_URL` only from
step 3 and drops the override knobs. Packaged builds (Android, Windows, the Linux tarball)
normally have no override file, so they use the baked values. The app prints the result once on
stderr / logcat, plus a line for every value the policy ignores:
`ghalbol env profile=… src=… GHALBOL_APP_ID=… GHALBOL_COORD_URLS=… GHALBOL_DELIVERY_URL=…`.

`GHALBOL_APP_ID` picks the data directory (`com.ghalbol` or `com.ghalbol.debug`), so an override
file must not change it unless you mean to use another identity store.

**Android:** `./scripts/build_android_app.sh` defaults to **debug** → development env (local dev
stack) and package `com.ghalbol.debug`. `--release` / `--aab` select production unless
`GHALBOL_ENV` is already exported (`cargo ghalbol-android-dev` exports `development`).

Coord and delivery **servers** read their own env — see `ghalbol_coord/README.md` and
`ghalbol_delivery/README.md`.
