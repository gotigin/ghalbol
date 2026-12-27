# Deploy `ghalbol_delivery`

The mailbox runs on the same server as coord. Everything is in one guide: [ghalbol_coord/deploy/README.md](../../ghalbol_coord/deploy/README.md).

| File | Use |
|------|-----|
| [`ghalbol-delivery.service`](ghalbol-delivery.service) | systemd unit, mailbox on `127.0.0.1:8770` |
| [`nginx-delivery.conf`](nginx-delivery.conf) | `delivery.ghalbol.com:55003` with TLS |

Update: `GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh delivery`. Move the waiting messages to another server: [Mailbox migration](../../docs/GHALBOL_DELIVERY.md#mailbox-migration-operator).
