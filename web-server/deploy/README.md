# Deploy — abilitare QUIC address discovery iroh

Questa cartella contiene gli script/artefatti che servono in produzione per
accendere il listener QUIC del relay (UDP/7842) e il sidecar di hot-reload
cert.

## Configurazione di produzione

- Clone sparse (cone `web-server`) sul server, sul branch di deploy, letto con una deploy key
  read-only.
- Segreti in `web-server/.env` (0600): `GRAFANA_PASSWORD`, `RELOAD_CERT_TOKEN`,
  `NPM_ADMIN_EMAIL`, `NPM_ADMIN_PASSWORD`. Un `docker-compose.override.yml` locale, non
  versionato, passa le credenziali admin a NPM al primo avvio.
- Swap di 2 GB (vedi "Memoria").
- NPM, configurato via API su `localhost:81/api`:
  - certificato Let's Encrypt del dominio pubblico del relay in `live/npm-1`
    (`CERT_WATCH_PATH=/certs/live/npm-1/fullchain.pem`);
  - proxy host del dominio verso `droplink-relay:8080`, con websocket e
    `client_max_body_size 0`, buffering spento e timeout di 3600 s;
  - custom location `/relay`, `/ping`, `/generate_204` verso `droplink-relay:3340`
    e `/api/cert` verso `lan-cert:8090`.
- `lan-cert`: `LAN_ZONE`, `LAN_NS`, `RELAY_NODE_ID` e `DNS_BIND` (l'IP pubblico del server: systemd-resolved
  occupa 127.0.0.53:53), ACME di produzione. Guida: `web-server/docs/lan-cert.md`.
- DNS della zona padre: record `A` del name server verso il server (senza proxy), delega `NS`
  della sottozona, `CAA issue` e `issuewild` con l'account ACME e `dns-01`. Il CAA della
  sottozona lo pubblica `lan-cert`.
- Firewall in ingresso: TCP 80, 443; UDP 7842; TCP e UDP 53 da ovunque. TCP 22, 81 (NPM) e
  3001 (Grafana) solo dagli IP di amministrazione.
- CT monitor: repository variable `LAN_ZONE`, secret `CERTSPOTTER_KEY` (vedi `docs/ct-monitor.md`).

Aggiornamento: `git pull && cd web-server && docker compose up -d --build`.

## Architettura

```
Internet
  │
  ├── TCP/443  ── NPM ── droplink-relay:8080 (axum gateway)
  │                └──── droplink-relay:3340 (/relay /ping /generate_204)
  │
  └── UDP/7842 ──────── droplink-relay:7842  (QUIC address discovery)

rete docker interna:
  cert-reloader ── inotify ── npm-letsencrypt volume (ro)
         │
         └── POST http://droplink-relay:8081/_internal/reload-cert
                                (Bearer RELOAD_CERT_TOKEN)
```

## Passi one-off in prod

Lanciare sul server (non nel container NPM):

```bash
# 1. Diagnostica: trova il path reale del cert nel volume
bash deploy/find-cert-path.sh
# → copia il path fullchain.pem indicato nell'output
```

Poi sul repository in prod:

```bash
# 2. Genera il token condiviso relay ↔ cert-reloader
openssl rand -hex 32
# → copialo in .env come RELOAD_CERT_TOKEN=<hex>

# 3. Popola .env partendo da .env.example
cp .env.example .env
$EDITOR .env
# impostare RELOAD_CERT_TOKEN, CERT_WATCH_PATH, KEY_PATH

# 4. Firewall del provider: aprire UDP/7842 in ingresso.
#    Con ufw locale:
sudo ufw allow 7842/udp

# 5. Rebuild + restart
docker compose build droplink-relay cert-reloader
docker compose up -d
```

## Memoria (server 2 vCPU, 4 GB)

`docker-compose.yml` assegna un `mem_limit` a ogni servizio. Lo swap sul disco
assorbe i picchi senza che il kernel termini un container:

```bash
sudo fallocate -l 2G /swapfile && sudo chmod 600 /swapfile
sudo mkswap /swapfile && sudo swapon /swapfile
echo '/swapfile none swap sw 0 0' | sudo tee -a /etc/fstab
echo 'vm.swappiness=10' | sudo tee /etc/sysctl.d/99-swap.conf && sudo sysctl --system
```

Consumo reale per container: `docker stats --no-stream`.

## Verifica post-deploy

```bash
# Listener UDP attivo sul container relay
docker exec droplink-relay ss -ulnp | grep 7842

# Log del relay: deve mostrare "QUIC address discovery listening on UDP/7842"
docker logs droplink-relay | grep -i quic

# Sidecar attivo e ha già fatto il primo reload al boot
docker logs droplink-cert-reloader | tail -5
# attesi: "watching /certs/...", "triggering reload", "OK (200)"

# Dall'esterno — il socket UDP risponde (banner QUIC, non analizzabile con nc ma il
# pacchetto non deve rimbalzare):
nc -u -v -w 1 share.droplnk.app 7842 < /dev/null; echo done

# Probe iroh (richiede iroh CLI installato lato client):
iroh doctor relay-urls https://share.droplnk.app
```

## Troubleshooting

- **Relay esce subito dopo il boot con "cert loading failed"**: `CERT_WATCH_PATH`
  non punta a un file PEM valido. Lanciare `find-cert-path.sh` e correggere `.env`.

- **cert-reloader risponde 401 all'endpoint reload**: `RELOAD_CERT_TOKEN`
  nei due container non coincide. Verificare che entrambi partano dallo stesso
  `.env`.

- **UDP/7842 silenzioso dall'esterno**: firewall chiuso. Controllare anche il
  firewall del provider cloud, non solo `ufw`.

- **NPM non rinnova più dopo un cambio**: niente a che fare con QUIC — è un
  problema NPM. Il nostro sidecar osserva soltanto, non interferisce.

## Cosa NON tocchiamo

- `/relay`, `/ping`, `/generate_204` su HTTPS/443 restano gestiti da NPM come
  prima.
- Il cert stesso è emesso e rinnovato da NPM; il relay lo legge in sola lettura.
- Il reload automatico di `CertResolver` (ogni 24h) resta attivo come
  safety net — il sidecar lo sovrascrive con un reload immediato a ogni rinnovo.
