# lan-cert: certificati LAN per dispositivo

Il container `lan-cert` emette a ogni dispositivo DropLink un certificato wildcard
`*.<slot>.<ZONE>` firmato da Let's Encrypt. Il browser apre così la web UI del
dispositivo in `https://<ip>.<slot>.<ZONE>`. Design e modello di minaccia:
`docs/certificati-lan-via-relay.md`.

Il binario `lan-cert` vive nel crate del relay (`src/bin/lan-cert/`) e usa la stessa immagine.
Il container fa due cose:

- DNS autorevole per la sottozona `<ZONE>`, su UDP e TCP 53.
- `/api/cert/handshake` e `/api/cert` su `:8090`, raggiunti da NPM come
  `https://share.droplnk.app/api/cert*`.

## Slot

Il nome del certificato non deriva dalla chiave. Il relay assegna a ogni chiave uno **slot**:
10 caratteri casuali in base32 minuscolo. La tabella slot → chiave sta in `/data/slots.json`.

- Una chiave con uno slot assegnato riceve sempre lo stesso.
- Una chiave nuova riceve dall'handshake uno slot **candidato**, prenotato per 10 minuti per
  quella chiave: il primo slot libero o, se non ce ne sono, un nome nuovo. La prenotazione non
  assegna lo slot e non conta nel tetto. Una prenotazione scaduta torna libera.
- Lo slot diventa assegnato solo dopo un'emissione riuscita in `POST /api/cert`, che verifica
  la firma della CSR. Solo allora un nome nuovo conta nel tetto di `NEW_SLOTS_PER_WEEK` (40)
  a settimana.
- Uno slot torna libero quando il suo ultimo certificato è scaduto da almeno 7 giorni e 2 ore.
  Le 2 ore coprono la retrodatazione di `not_before` di Let's Encrypt. Così il vecchio
  proprietario non ha più un certificato valido per quel nome.
- Se l'esito di un ordine finalizzato è incerto (timeout o errore di rete dopo l'invio della
  CSR, catena illeggibile), lo slot passa comunque alla chiave. Un rifiuto esplicito di Let's
  Encrypt alla finalizzazione (problem document) è un fallimento: lo slot non viene assegnato e
  l'ordine non conta in nessun tetto. Nel caso incerto la scadenza vale la durata massima
  del profilo: 7 giorni per `shortlived`, 90 giorni per gli altri profili o con `ACME_PROFILE` vuoto.

Let's Encrypt tratta come rinnovo un ordine con lo stesso insieme di nomi, senza guardare la
chiave, e i rinnovi non contano nel limite di 50 certificati a settimana per dominio
([Rate Limits](https://letsencrypt.org/docs/rate-limits/)). Riusare gli slot consuma budget
solo quando il pool cresce.

I certificati usano il profilo ACME `shortlived` (6 giorni, `ACME_PROFILE`). Il servizio
restituisce il certificato in cache finché resta più di metà della sua durata. L'app
rinnova quando ne resta meno di metà: con 6 giorni, a 3 giorni dalla scadenza.

## DNS

| Query | Risposta |
|---|---|
| `SOA`/`NS` di `<ZONE>` | `LAN_NS` |
| `CAA` di `<ZONE>` | `issue` e `issuewild` `"letsencrypt.org; accounturi=<account>; validationmethods=dns-01"` |
| `A` di `<ip>.<slot>.<ZONE>` | l'IP dell'etichetta, solo se privato (RFC 1918, link-local) |
| `AAAA` di `<ip>.<slot>.<ZONE>` | l'IP dell'etichetta, se ULA, link-local o globale unicast (`2000::/3`) |
| `A` di un IPv4 pubblico, `AAAA` di altri IPv6 (multicast, loopback) | `NXDOMAIN` |
| `TXT` di `_acme-challenge.<slot>.<ZONE>` | valore della verifica DNS-01 in corso |
| nome fuori dalla zona | `REFUSED` |

IPv4 nell'etichetta: `192-168-1-49`. IPv6: i `:` diventano `-`, per esempio `fd00--1`.

## API

Le due richieste portano `Authorization: DropLink <node_id> <token> <firma>`, la prova di
ammissione al relay descritta in `docs/certificati-lan-via-relay.md`. Se manca o non è valida la
risposta è 401. `lan-cert` verifica il token con `RELAY_NODE_ID`, la chiave pubblica del relay.

`POST /api/cert/handshake` con body `{"spki": "<base64 della SubjectPublicKeyInfo DER>"}`.

| Codice | Caso |
|---|---|
| 200 | `{"zone", "slot"}`: lo slot assegnato o il candidato prenotato per 10 minuti |
| 400 | `spki` non valida |
| 429 | più di 5 prenotazioni nuove all'ora dallo stesso IP, oppure pool pieno, con `Retry-After`. Gli handshake idempotenti non contano |
| 503 | `LAN_ZONE` vuota: l'app resta in HTTP |

`POST /api/cert` con body `{"csr": "<PEM>"}`. La CSR contiene un solo SAN, `*.<slot>.<ZONE>`.

| Codice | Caso |
|---|---|
| 200 | `{"chain_pem", "not_after", "zone"}` |
| 400 | CSR non valida, firma errata o chiave diversa da ECDSA P-256 |
| 409 | SAN diverso da `*.<slot della chiave>.<ZONE corrente>`: il body `{"zone", "slot"}` porta i valori corretti per quella chiave |
| 429 | più di 5 ordini nuovi all'ora dallo stesso IP o più di 20 in totale, con `Retry-After`. Il totale non conta gli ordini falliti prima della finalizzazione |
| 502 | ordine ACME fallito o oltre 120 secondi |
| 503 | `LAN_ZONE` vuota |

Il limite per IP usa `X-Real-IP` e raggruppa gli IPv6 per /64. Il servizio esegue un ordine ACME
alla volta. Un certificato in cache non conta nel limite.

## Protezioni

Il rischio principale è l'integrità della tabella: chi la modifica ottiene un certificato
valido per il nome di un altro dispositivo. La riservatezza conta poco, perché i nomi finiscono
comunque nei log CT.

- La tabella cambia solo dentro `lan-cert`, con handshake ed emissione. Non esistono API di
  scrittura né porte di amministrazione.
- Il volume `/data` è montato solo in `lan-cert`. Tabella, account e log di audit hanno permessi
  0600.
- Le credenziali dell'account ACME stanno in `/data/account-<hash>.json` (0600) o in un docker
  secret indicato da `ACME_ACCOUNT_FILE`. Non finiscono mai nei log.
- Container: utente non root (10001), root filesystem in sola lettura, `cap_drop: ALL`,
  `no-new-privileges`, rete `lan-cert` condivisa solo con NPM. La porta 53 non richiede
  `NET_BIND_SERVICE`: la sysctl `net.ipv4.ip_unprivileged_port_start=53` vale solo nel
  namespace di rete del container. Con un utente non root, `cap_add` non darebbe comunque una
  capability effettiva.
- Log di audit in `/data/audit.log`, una riga JSON per ogni emissione: data, evento
  (`assign`, `reassign`, `renew`, con suffisso `-uncertain` se l'esito è incerto), slot,
  fingerprint SPKI, IP. Il servizio apre il file solo in append.
- CAA RFC 8657: solo l'account ACME del relay e solo DNS-01 possono emettere per la zona. Il DNS
  di `lan-cert` pubblica il CAA all'apice della sottozona; Cloudflare pubblica lo stesso sul
  dominio padre (vedi sotto).

Il rilevamento sta fuori dal relay: un monitor esterno in GitHub Actions legge i log
Certificate Transparency della zona e verifica le regole del pool. Il relay non esegue un
controllo CT proprio, perché un relay compromesso spegnerebbe il suo.

## Configurazione Cloudflare (a mano)

Produzione: dominio dedicato `droplnk.net`, sottozona `lan.droplnk.net`. L'esempio usa il relay
all'IP `203.0.113.10`. Il dominio è separato da `droplnk.app`: un sito sotto la zona finisce
in una blocklist senza toccare il dominio dell'app.

1. Nella zona `droplnk.net` crea il record del nameserver. Imposta il proxy su
   "DNS only" (nuvola grigia): Cloudflare non può fare da proxy al DNS.

   | Tipo | Nome | Valore | Proxy |
   |---|---|---|---|
   | `A` | `ns1` | `203.0.113.10` | DNS only |
   | `AAAA` | `ns1` | IPv6 del relay, se c'è | DNS only |

   Questo record fa da glue: `ns1.droplnk.net` sta nella zona padre, quindi Cloudflare lo
   risolve senza interrogare la sottozona.

2. Crea la delega della sottozona:

   | Tipo | Nome | Valore |
   |---|---|---|
   | `NS` | `lan` | `ns1.droplnk.net` |

3. Crea i record CAA sul dominio padre. L'URI dell'account compare nel log di `lan-cert` e nella
   risposta `CAA` della sottozona:

   ```bash
   dig +short CAA lan.droplnk.net
   ```

   | Tipo | Nome | Tag | Valore |
   |---|---|---|---|
   | `CAA` | `droplnk.net` | `issue` | `letsencrypt.org; accounturi=<account>; validationmethods=dns-01` |
   | `CAA` | `droplnk.net` | `issuewild` | `letsencrypt.org; accounturi=<account>; validationmethods=dns-01` |

   Staging e produzione hanno account diversi. Aggiorna i record quando passi a produzione.
   Il CAA sul dominio padre vale solo se il dominio non ha altri certificati: su `droplnk.app`
   bloccherebbe i rinnovi HTTP-01 di NPM.

4. Verifica la delega da una macchina esterna:

   ```bash
   dig +trace NS lan.droplnk.net
   dig @1.1.1.1 A 192-168-1-49.aaaaaaaaaa.lan.droplnk.net
   ```

   La seconda query risponde `192.168.1.49`.

## Server del relay

1. Apri la porta 53 in ingresso, UDP e TCP, nel firewall del provider e in `ufw`:

   ```bash
   sudo ufw allow 53/udp
   sudo ufw allow 53/tcp
   ```

2. Se `systemd-resolved` occupa la porta 53 su `127.0.0.53`, Docker non riesce a legare
   `0.0.0.0:53`. In quel caso imposta `DNS_BIND=<IP pubblico del relay>` in `.env`.

3. Aggiungi a `.env`:

   ```
   LAN_ZONE=lan.droplnk.net
   LAN_NS=ns1.droplnk.net
   # NodeID del gateway, dal log di avvio di droplink-relay. Senza, nessuno è ammesso.
   RELAY_NODE_ID=<64 caratteri esadecimali>
   # Default: staging. Produzione:
   # ACME_DIRECTORY=https://acme-v02.api.letsencrypt.org/directory
   ```

   L'account ACME si crea al primo avvio in `/data` (volume `lan-cert-data`), uno per directory.
   Passando a produzione, rimuovi i certificati di staging da `/data/certs/`: la cache non
   distingue la CA.

4. In NPM, sull'host `share.droplnk.app`, aggiungi una custom location `/api/cert` verso
   `http://lan-cert:8090`. NPM confronta il prefisso, quindi la stessa location serve anche
   `/api/cert/handshake`. NPM imposta `X-Real-IP`, che il servizio usa per il limite per IP.
   NPM raggiunge `lan-cert` sulla rete Docker `lan-cert`.

5. Avvia e verifica:

   ```bash
   docker compose up -d --build lan-cert npm
   deploy/lan-cert-test/test-cert.sh https://share.droplnk.app/api/cert ns1.droplnk.net 53
   ```

   Lo script si presenta come l'app installata sul computer da cui parte: legge chiave e token
   da `~/.droplink` (o `DROPLINK_DATA_DIR`), quindi l'app deve essere stata ammessa dal relay
   almeno una volta. Richiede OpenSSL 3.

## Bloccare uno slot

Uno slot bloccato perde ogni nome: il DNS risponde `NXDOMAIN` a `*.<slot>.<ZONE>` e a
`_acme-challenge.<slot>.<ZONE>`, e `POST /api/cert` risponde 403 a emissione e rinnovo. Il relay
non prenota più lo slot per un'altra chiave. Il certificato già emesso resta valido fino alla
scadenza (6 giorni con `shortlived`), ma i suoi nomi non risolvono più.

1. Trova lo slot nel log di audit o nell'host segnalato (`<ip>.<slot>.<ZONE>`).
2. Aggiungilo a `.env`, separato da virgola dagli altri:

   ```
   LAN_BLOCKED_SLOTS=xj4bnp4pah,7jceehrqfu
   ```

3. Riavvia il servizio e verifica:

   ```bash
   docker compose up -d lan-cert
   dig @ns1.droplnk.net A 192-168-1-49.<slot>.lan.droplnk.net   # status: NXDOMAIN
   ```

Per sbloccare, togli lo slot da `LAN_BLOCKED_SLOTS` e riavvia.

## Record della Public Suffix List

**Stato al 12 novembre 2026: richiesta non inviata. Riverificare entro il 12 maggio 2027.**

La lista rifiuta con buona probabilità i progetti sotto le migliaia di utenti. Al 12 novembre
2026 le installazioni sono 513 (274 Windows, 239 iOS e macOS; Android in approvazione).
Gli altri requisiti sono soddisfatti:

- `droplnk.net` scade l'11 novembre 2029. Alla data della richiesta servono più di 2 anni residui.
- Contatto per gli abusi: `https://droplnk.app/abuse/`.
- Email di ruolo: `info@droplnk.app`. Account che invia: `adapt-to-it`.
- Voce: `lan.droplnk.net`, sezione PRIVATE, organizzazione "DropLink".

Alla riverifica: conta le installazioni, controlla la scadenza del dominio e rileggi le
[linee guida](https://github.com/publicsuffix/list/wiki/Guidelines). La richiesta deve
dichiarare il limite di Let's Encrypt tra i limiti di terzi e non può avere lo scopo di
aggirarlo: per quel limite vale la deroga di Let's Encrypt (vedi "Limiti").

La richiesta di inserimento di `lan.droplnk.net` nella Public Suffix List chiede un record
`TXT` su `_psl.lan.droplnk.net` con l'URL della pull request. Il nome sta nella sottozona,
quindi lo serve `lan-cert`. Quando la pull request esiste:

```
LAN_PSL_TXT=https://github.com/publicsuffix/list/pull/<numero>
```

```bash
docker compose up -d lan-cert
dig @1.1.1.1 +short TXT _psl.lan.droplnk.net
```

Vuota, il nome non esiste (`NXDOMAIN`). Tieni il record finché la voce resta nella lista.

## Test locale

`deploy/lan-cert-test/run.sh` avvia `lan-cert` con Pebble, la CA ACME di test di Let's Encrypt,
con lo stesso hardening di produzione, e lancia `test-cert.sh` sulla porta DNS 5300. Non serve
un dominio né un relay: lo script genera la chiave di un relay finto e il token di un'app ammessa.

## Limiti

- Il primo certificato di ogni slot nuovo conta nei 50 a settimana di Let's Encrypt. Oltre
  40 dispositivi nuovi a settimana servono la deroga o la Public Suffix List.
- Let's Encrypt ammette 5 certificati a settimana per lo stesso insieme di nomi: un rinnovo
  ogni 4 giorni ne usa 2.
- I limiti per IP vivono in memoria: un riavvio li azzera.
- Il servizio si fida di `X-Real-IP` da qualunque container della rete `lan-cert`. Se NPM sta
  dietro il proxy di Cloudflare, configura il real IP in NPM: altrimenti tutti i client
  condividono un solo contatore.
- Le connessioni DNS su TCP durano al massimo 10 secondi, ma il loro numero non ha un tetto.
- I router con protezione dal DNS rebinding bloccano le risposte con IP privati. Su quelle
  reti l'app usa il ripiego HTTP.
