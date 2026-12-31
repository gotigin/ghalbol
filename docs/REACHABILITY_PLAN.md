# When a network blocks our servers

Two people who have the app must be able to go on talking when somebody blocks `ghalbol.com`, without installing or setting anything. The app looks for another way to the **same** two servers by itself, and goes back to the usual one when it works again. This is very hard to block, not impossible. Code: `ghalbol_core::reachability`.

What stays as it is: text, voice notes and files go to the mailbox (`ghalbol_delivery`), calls go device to device with coord's help ([DESIGN.md](DESIGN.md), [TRANSPORT.md](TRANSPORT.md)). A block is no reason for a different design: no mail over a DHT, no text sent only while both are online.

## The three ways

| | Way | What it gets around |
|---|---|---|
| 1 | **Direct**: always first, and all there is on a normal network | – |
| 2 | **Unnamed**: the same server by its known address, without its name in the open part of the connection | A name server that lies about `ghalbol.com`; a filter that looks for the name |
| 3 | **Tor**, built into the app (Arti, the Tor Project's library) | Also a block of the server's address |

On way 2 the certificate is checked in full, for the right name, as on way 1. An address is only used after such a check has passed. Without a name in the connection the server has to show the certificate of our server by default (`default_server` in the nginx files).

Way 3 enters Tor directly if that works. Otherwise it goes in through a disguised entrance: **WebTunnel** (looks like a visit to an ordinary website; the Tor Project's service for apps gives out the current ones) and then **meek** (requests to a large content network). Both are written in Rust in `entrances.rs`; no other program is started. If another Tor already runs on the device (system Tor, Tor Browser, Orbot on port 9050 or 9150) and really leads to our server, it is used and ours isn't started.

Tor sees where a connection goes, not what it carries. Inside is the usual TLS to our server, and in that the messages are encrypted for the recipient.

## When another way is tried

Never because of any error, only when the failure looks like a block:

| Failure | Examples | Another way? |
|---|---|---|
| No network | Airplane mode, no route | No |
| Local network | Wi-Fi with a login page; the neutral question fails too | No |
| Refused by our server | HTTP 401 | No |
| **Likely a block** | Timeout, reset or missing name for our server while a neutral place answers (`connectivitycheck.gstatic.com`, else `cp.cloudflare.com`) | **Yes**: way 2 at once, way 3 once it is certain |
| Unclear | "Connection refused" | After two failures and a good answer to the neutral question |

Local addresses and plain IP addresses (development servers) never leave way 1.

- The way is kept **per server name**: a blocked mailbox does not send calls through Tor.
- Way 3 starts only when way 2 has failed and it is certain that the server is blocked, and not down (next section).
- The call screen says **Hidden route** while a call goes through Tor on either side (`call_way.rs`; the other side learns it from `slow` in the handshake).
- Way 3 does not start during a call that goes straight between the two devices: such a call needs no server. It starts after the call if it is still needed. If Tor was needed before the call, to find the other person, it stays for messages and other calls; voice and picture don't go through it as long as the direct path is up.
- While another way is looked for, the usual one is tried again: on a weak line it often works first. Starting it does not hold anything up: whoever waits for a connection is told when Tor is ready.
- An entrance that makes no progress for 25 seconds (12 if nothing answers at all) is given up for the next one; meek gets 2 minutes, because it is slow: its first start takes some minutes, later ones seconds. Its first answer alone often takes 7 to 11 s, so Arti's fixed limits for it (5 and 10 s) last three times as long there (`tor.rs`, `Clock`). Each entrance also has its own `state` folder: Arti learns how fast circuits usually are, and what it learned on a direct way is too short for meek. The entrance that worked is tried first the next time. The last WebTunnel entrances are kept on the device (`tor/entrances` in the app's own folder) for when the list of them is blocked too.
- An entrance can stop working while it is in use. After two connections in a row without any answer, Tor is asked for the two neutral places. If neither answers within 15 s (meek: 40 s), but one does without Tor, the entrance is given up, the search starts again at once, and our servers move over to the new entrance. After a change of network the same question is asked at once, and Tor starts again with the entrance it had, if it is needed there.
- Tor keeps one path for about 10 minutes. If its last relay does not get through to our server, the same connection is tried at once on up to two other paths, and later connections to that server take the new one.
- A call waits three times as long for an answer when one side takes Tor, and eight times as long (up to 24 s) when one side has to go in through meek. Both sides learn it from `slow` and `slowest` in the handshake (`reachability::Pace`). There a call also rings for up to 90 s instead of 45, and somebody who came too late to a connection gets 45 s instead of 20 for the next one. Calls that way hold, but the voice has many gaps: it is the last resort.
- After a failed start Tor rests for 30 s, then twice as long each time up to 8 minutes, or until the network changes.
- Tor ends 5 minutes after its last use.
- Texts have a connection of their own (`blocking_upload_texts`). Through Tor it stays open for 40 s after a text, because opening one takes seconds there, by meek more than ten.

## A block, or our server is down?

A silent server looks the same in both cases. Without our server the difference shows in how this network treats our **name** (`certain.rs`). One of these is enough for way 3, at once:

- A neutral place (the two from above) answers a TLS greeting that asks for another strange name, but not the same greeting with the name of our server, twice in a row.
- The device's name lookup gives an address that no public server can have, or something else than Cloudflare's or Google's name service, while neither is an address of ours that the app knows.
- Our server was reached through Tor during the last 3 days while the direct way was shut (`server_blocked` in the app's own folder, only the time).

Otherwise only time counts, with a good answer to the neutral question at every failure: 90 seconds of silence, 3 minutes of refusals, or 20 seconds if our other server answers. A failure without a working network, or a gap of 10 minutes, starts the count again. So a server that restarts never starts Tor. A network that blocks nothing but our address costs up to 2 minutes, the first time.

When Tor is ready it asks our server too. No answer from two different places means that it is down: Tor ends, and looks again after 2 minutes at the earliest, then at growing distances. If the usual way works again by then, Tor isn't used.

## Back to the usual way

While a server is on way 2 or 3, `usual_way.rs` looks again after 2 minutes, then at growing distances up to 30 minutes, but not during a call through our server. If way 1 works, everything goes back to it. On Tor it also looks for a faster way 2. A new mailbox connection doesn't wait for that: if the call server was reached on way 1 in the last 2 minutes, way 1 is tried 3 seconds after the other way, and the first one that opens is used. A change of network starts from way 1.

## New server addresses

The app knows our address (IPv4 and IPv6) from the start and keeps the last one that worked on way 1 (`server_addresses` in the app's own folder). If no known address works, it asks two name services by HTTPS (Cloudflare `1.1.1.1`, Google `8.8.8.8`), and while on Tor it asks through Tor. A wrong answer does no harm: the certificate decides.

## Calls

| Way to the servers | Call |
|---|---|
| Direct or unnamed | As always |
| Tor | Setting up takes longer. Sound and picture go straight between the devices if they find each other. If they can't, they pass through the bridge over Tor. How good that is depends on Tor's servers at that moment: from fluent (one test) to a poor picture |

Sound and picture never take Tor while a direct path exists. The chat says so while the app looks for a hidden route (`host::delivery_offline_hint`), and nothing once it is connected.

A call through Tor shares one connection between voice and picture, and Tor pauses for seconds. The voice comes first: the first picture leaves 3 s after the voice, pictures take 150 kbit/s at most and wait while anything queues. A device tells the peer in `video_on` that its way is slow, so that the peer sends no more either. A silent connection is given up after three times the usual time, on both sides: a device on Tor says so in the handshake (`slow`), otherwise the peer with a good network would close the connection during a pause. A version without `slow` still closes it after the usual time; the call then goes on over a new connection.

By meek a call connects, but more than half of the voice is missing. Messages work, some seconds each.

## Limits

A network that blocks our name, our address, all of Tor and its lists of entrances still stops the app. So does one that lets only chosen addresses through.

## Looking at it

`host::reachability_status()` gives the way and the last failure. The app log says every change under `reachability`.

## Tested on 2026-12-29

| Where | Result |
|---|---|
| Android 12, two emulators, servers and Tor's relays blocked | WebTunnel: Tor ready after 21 s, messages 2 to 4 s, video call without missing voice, message and call arrive in forced idle. meek: ready after 81 to 91 s the first time and 15 to 22 s later, messages 13 to 17 s |
| Android 12, only the name blocked | Way 2 after 2 to 5 s, no Tor |
| Windows Server (GitHub), the app's engine without its window, packets to our server dropped | Tor connected 22 s after the start, messages, a video call, back to way 1; all three entrances connect |

| Android 8 tablet, before the last corrections, blocks simulated in the app | Servers blocked: Tor ready after 23 s. Tor's relays too: WebTunnel after 41 s. The list of entrances too: no way through |
| Linux, private test internet, one side on Tor with pauses of 4 s, 45 s video call | No connection given up, no voice packet lost. Against the version before: a new connection after each long pause, the call goes on |
| meek from a computer on a home network in India, Tor's list from before | 6 of 6 starts, 16 to 38 s. A tablet there: 4 of 4 with a fresh Tor folder, never after a day of use (before the correction below) |
| Linux, private test internet, first answer of meek after 11 s, and after 18 s with pauses of 4.6 s every 20 s | Ready after 12 s and 18 to 19 s (8 of 8 starts). Before: never |
| The same network, meek after long use of the direct way | Before: never, as on the tablet. With a `state` of its own: ready after 9 to 13 s (4 of 4 starts) |

Private test internet, 2026-12-30, this version against the one before:

| What happens | Before | Now |
|---|---|---|
| Our server silent for 25 s | Tor | No Tor |
| Our server silent for good | Tor after 12 s, stays | One look through Tor after 2 minutes: down, Tor ends |
| Our server silent for 100 s during a direct video call | Tor beside the call | No Tor; 28 pictures/s |
| Name blocked | Way 2 at once | The same |
| Name, address and Tor's servers blocked; the list of entrances too | First message after 26 s | The same |
| Only the address blocked | First message after 16 s | 112 s the first time, 16 s at the next start |
| Name, address and Tor's servers blocked during a direct call | | No Tor in the call, ready 14 s after its end |

Private test internet, 2026-12-31, for 1.4.0:

| What happens | Result |
|---|---|
| The entrance in use stops working | New entrance found; messages go on after about 60 s, none lost |
| Block begins while the app runs | Messages go on after 38 s, none lost |
| Block ends, also during a call through Tor | Back to way 1, the call goes on, no message lost |
| Only the mailbox blocked | First message after 37 s |
| 5 of 7 last relays don't get through to our server any more | Messages go on without a stop (before: only after about 10 minutes) |
| From one blocked network into another | Messages go on after 17 s |
| From a blocked network into a free one | Way 1 at once |

Not tested: a real block in a real country, the Windows app with its window during a block.

## Related

- [TRANSPORT.md](TRANSPORT.md) § "When our servers are blocked"
- [GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md), [COORDINATION_SERVER.md](COORDINATION_SERVER.md)
