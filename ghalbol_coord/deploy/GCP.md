# Production — `coord.ghalbol.com`

Edit the config block at the top of `deploy/deploy_server.sh` (GCP target), then from repo root:

```bash
./ghalbol_coord/deploy/deploy_server.sh
```

`deploy_server.sh` renders the systemd unit with:

| Variable | Role |
|----------|------|
| `GCP_*` | `gcloud` target |
| `COORD_URL` | Post-deploy verify |
| `GHALBOL_COORD_LISTEN` | Loopback HTTP listen behind nginx |

Presence + WAN call bridge WSS share the same HTTPS vhost. See [README.md](README.md).

## Why this VM is set up the way it is (checked 2026-12-21)

Keep these choices unless there is a measured reason to change them.

| Setting | Value | Why |
|---------|-------|-----|
| Region / zone | `us-central1-a` (Iowa) | Google's Always Free `e2-micro` VM exists only in `us-west1`, `us-central1` and `us-east1`. Any other region (Mumbai included) bills the same VM at normal rates. |
| Machine | `e2-micro`, standard (not spot) | Covered by Always Free; coord idles at load ~0.00 with ~950 MB RAM. |
| Boot disk | 20 GB `pd-balanced` (SSD) | Not free (~$2/month). Kept on purpose: the free `pd-standard` is a hard disk with ~20–45 IOPS at 30 GB versus ~3,000 for balanced, so reboots, updates, deploys and any memory pressure (no swap) get much slower. |
| External IPv4 | static `ghalbol-coord-ip`, **Premium** network tier | ~$3.65/month (Google bills in-use IPv4 even on the free VM). Premium carries traffic on Google's own network to near the user, which keeps relayed calls from India faster and steadier than Standard tier. Standard would also need a new IP and DNS change. |
| Firewall | 22, 80, 443, 55003 (delivery via tunnel), 4002 (reserved, nothing listens); UDP 3478 and 3479 (address service, rules `ghalbol-addr` and `ghalbol-addr-v6`) | The default RDP rule (3389) was removed 2026-12-21; this is a Linux VM. |

Running cost today: about $5–6/month (IP + disk). Call relaying (the coord bridge, over 443) is the cost that grows with users: Premium tier gives 1 GB/month free egress, then about $0.12/GB to Asia.

GCP vs AWS for this same setup (2026-12-21): AWS has no always-free VM for new accounts (only time-limited credits), so the equivalent is ~$7/month on Lightsail or ~$11/month on EC2. GCP stays cheapest at current size.
