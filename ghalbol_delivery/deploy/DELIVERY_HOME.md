# Home delivery (`delivery.ghalbol.com`)

```text
app ──wss──▶ delivery.ghalbol.com:55003  (GCP coord VM, nginx TLS)
                 └─▶ 127.0.0.1:18770 on the VM ◀── ssh -R reverse tunnel ── home PC 127.0.0.1:8770 (mailbox)
```

| Piece | Port |
|-------|------|
| Mailbox on the home PC | loopback **8770** (never exposed) |
| Tunnel end on the VM | loopback **18770** |
| Public WSS on the VM | **55003** (nginx, Let's Encrypt) |

The home PC dials out, so the home router needs no open port and the home IP never goes into DNS.

## Home PC (once, and after each server update)

```bash
./ghalbol_delivery/deploy/install_delivery_home.sh
```

Builds and installs `ghalbol-delivery` and `ghalbol-delivery-tunnel` (user systemd units). The first run makes the tunnel key `~/.ssh/ghalbol-delivery-tunnel`; add its `.pub` to `~/.ssh/authorized_keys` of the VM user named in the installer.

## GCP front (once)

```bash
CERTBOT_EMAIL=you@example.com ./ghalbol_delivery/deploy/setup_delivery_front_gcp.sh
```

Installs [`nginx-delivery-gcp.conf`](nginx-delivery-gcp.conf) on the VM and gets the certificate there with Let's Encrypt's HTTP check on port 80. certbot's timer on the VM renews it; nothing on the home PC is involved. Needs the VM firewall open on TCP 80 and 55003.

## Check

```bash
./ghalbol_delivery/deploy/verify_delivery.sh
```
