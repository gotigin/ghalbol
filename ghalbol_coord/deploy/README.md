# Deploy the servers

One Linux server runs both programs behind nginx. How names and servers fit together: [docs/SERVERS_AND_DNS.md](../../docs/SERVERS_AND_DNS.md).

| | coord | delivery |
|---|---|---|
| Public | `https://coord.ghalbol.com`, UDP 3478 and 3479 | `wss://delivery.ghalbol.com:55003` |
| Program on loopback | `127.0.0.1:8765` | `127.0.0.1:8770` |
| Unit | [`ghalbol-coord.service`](ghalbol-coord.service) | [`ghalbol-delivery.service`](../../ghalbol_delivery/deploy/ghalbol-delivery.service) |
| nginx | [`nginx-coord.conf`](nginx-coord.conf), also port 80 for both | [`nginx-delivery.conf`](../../ghalbol_delivery/deploy/nginx-delivery.conf) |
| Data | `/var/lib/ghalbol-coord`: who is online, traffic of the month | `/var/lib/ghalbol-delivery`: the mailbox |

Local development needs none of this: `scripts/dev-servers.sh up`, or [`run_server.sh`](run_server.sh) for coord alone.

## Update the programs

```bash
GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh --check          # look only
GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh coord delivery   # or one of them
```

The script builds the current commit, checks that the program can start on the server, replaces it and restarts it. When the new one does not answer, it puts the one before back. That one stays as `/usr/local/bin/ghalbol-….before`. It refuses to update coord while no [monthly traffic limit](../../docs/COORDINATION_SERVER.md#monthly-traffic-limit) is set.

A restart of coord cuts calls that go through the server; they connect again. A restart of delivery pauses messages for some seconds; they wait on the sender's device. Every update has to keep older apps working.

Units and nginx are changed by hand. After a change in this repository, compare them with the files on the server.

## A new server

Ubuntu, a fixed address, and in its firewall TCP 22, 80, 443, 55003 and UDP 3478, 3479. DNS for both names points to it.

```bash
# on the server
sudo apt-get install -y nginx certbot
for p in coord delivery; do
  sudo useradd --system --home-dir /var/lib/ghalbol-$p --shell /usr/sbin/nologin ghalbol-$p
  sudo install -d -o ghalbol-$p -g ghalbol-$p -m 700 /var/lib/ghalbol-$p
done
# certificates, while nginx still shows its first page; renewed by certbot's own timer
for n in coord delivery; do
  sudo certbot certonly --webroot -w /var/www/html -d $n.ghalbol.com --deploy-hook "systemctl reload nginx"
done
```

Then:

1. Copy the programs (`cargo build --release -p ghalbol_coord -p ghalbol_delivery`) to `/usr/local/bin`.
2. Copy the units to `/etc/systemd/system`. Set the traffic limit with `sudo systemctl edit ghalbol-coord`:

   ```ini
   [Service]
   Environment=GHALBOL_COORD_MONTH_GB=<what the server includes>
   Environment=GHALBOL_COORD_EXTRA_GB=<what may be paid for beyond that>
   ```

3. `sudo systemctl enable --now ghalbol-coord ghalbol-delivery`
4. Copy the nginx files to `/etc/nginx/sites-available`, link them in `sites-enabled`, remove the link `default`. In `/etc/nginx/nginx.conf` raise `worker_connections` (8192) and `worker_rlimit_nofile` (20000): every waiting app holds two connections for each server. `sudo nginx -t && sudo systemctl reload nginx`
5. `scripts/deploy_servers.sh --check`, `sudo certbot renew --dry-run`, then a text and a call with two devices.

Ubuntu's daily security update can restart both programs. Set the time of `apt-daily-upgrade.timer` to the night of most users.

## Move to another server

Devices keep the old address for as long as their DNS remembers it, so the old server passes everything on until nobody uses it.

1. Prepare the new server as above, with certificates for the same names. The old nginx can pass `/.well-known/acme-challenge/` on to it before DNS changes.
2. On the old server, change `proxy_pass` for coord to `https://<new address>`. nginx needs `proxy_ssl_server_name on`, `proxy_ssl_name <name>`, `proxy_ssl_verify on`, `proxy_ssl_trusted_certificate <CA file>` and `proxy_ssl_verify_depth 5`: with the default of 1 it refuses the chain of Let's Encrypt. On the new server let nginx take the device's address from `X-Real-IP`, for the old server's address only (`set_real_ip_from`, `real_ip_header`).
3. Move the mailbox: [Mailbox migration](../../docs/GHALBOL_DELIVERY.md#mailbox-migration-operator). Never run two mailboxes at once.
4. Change DNS.
5. When no device comes over the old server any more, remove `set_real_ip_from` first: the old address will belong to somebody else. Then switch the old server off.

## Smoke test

```bash
COORD_URL=http://127.0.0.1:18865 ./ghalbol_coord/deploy/smoke_coord.sh   # local coord, not production
```
