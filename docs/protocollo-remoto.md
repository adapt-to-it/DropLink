# Protocollo remoto DropLink, versione 2

Non c'è compatibilità con la versione 1.

Questo documento è la fonte: il codice lo segue. Tipi, firme e costanti stanno in un solo crate
(§12), usato sia dal core sia dal relay.

"Deve" indica un obbligo. Dove non è scritto altro, chi riceve un messaggio che viola un obbligo
risponde con un errore (§9) e non cambia stato.

## 1. Modello di fiducia

Va letto per primo, perché decide tutto il resto.

Il relay **è fidato** per:
- il controllo degli accessi: conosce `node_id` e id dei file di ogni share, quindi può
  scaricare ciò che è condiviso, con o senza password;
- la corrispondenza tra codice e mittente, quando il codice è digitato a mano;
- i download dal browser, che passano in chiaro dentro il relay.

Il relay **non è fidato** per:
- sostituire il mittente quando chi riceve ha il link completo (§4.2);
- leggere il traffico tra due app: è cifrato da iroh da un capo all'altro, e il DERP inoltra
  solo pacchetti cifrati. Vale contro un relay che osserva, non contro uno che agisce.

Il protocollo **non dimostra** che un client è DropLink: con il codice aperto è impossibile.
Rende invece ogni uso attribuibile a una chiave (`hello`, §5.1) e limitabile per chiave e per IP.

## 2. Attori e canali

Attori: mittente, ricevente nativo, browser, relay, gateway (l'endpoint iroh del relay che
scarica dal mittente per conto del browser).

| # | Canale | Chi lo apre | Trasporta |
|---|---|---|---|
| 1 | WebSocket `/ws` | ogni client nativo | ammissione, pubblicazione, risoluzione |
| 2 | HTTP | solo il browser | pagina, password, download via gateway |
| 3 | DERP iroh | chi è stato ammesso sul canale 1 | pacchetti QUIC cifrati |
| 4 | QUIC `droplink/stream/1` | ricevente nativo o gateway verso il mittente | i byte dei file |

Regola: un client nativo parla con il relay solo sul canale 1. L'unica eccezione dichiarata è
in §7.1.

## 3. Identità

- **`node_id`**: chiave pubblica ed25519 dell'installazione, 64 caratteri esadecimali minuscoli.
  È l'unica identità di un client. `install_id` non esiste più.
- **Relay**: identificato dal suo host (`host` o `host:porta`, minuscolo, porta omessa se è
  quella predefinita dello schema). Lo garantisce TLS.
- Un `node_id` ha **al più uno share attivo**. Una connessione porta al più uno share.

## 4. Codice e link

### 4.1 Codice

6 caratteri `[A-Z0-9]`, scelti a caso dal relay. In ingresso si accettano minuscole, spazi e
`-`, che vengono normalizzati.

### 4.2 Link

```
https://<relay>/t/<CODICE>#<node_id>
droplink://receive/<CODICE>#<node_id>
```

Il frammento `#<node_id>` lo aggiunge il mittente, non il relay, e non viene mai inviato al
relay. Chi riceve un link con il frammento **deve** rifiutare lo share se il `node_id` risolto
è diverso (`sender_mismatch`). Chi digita il codice si fida del
relay (§1).

Il link `droplink://` non porta il relay: vale per il relay configurato nell'app.

### 4.3 Lettura dell'input

Una sola funzione, nel crate, legge codice, link `https` e link `droplink://` e restituisce
`{relay?, codice, node_id?}`. Le app passano il testo grezzo e non controllano nulla.

Il relay usato è quello del link, se c'è; altrimenti quello configurato. Il valore predefinito
è una sola costante nel crate.

## 5. Canale 1: WebSocket `/ws`

Messaggi di testo JSON con il campo `type`. Dimensione massima 1 MiB.

| `type` | Verso | Campi |
|---|---|---|
| `challenge` | relay → client | `v`, `nonce` |
| `hello` | client → relay | `v`, `node_id`, `sig`, `token?` |
| `welcome` | relay → client | `derp_token` |
| `register` | client → relay | `share_id?`, `addresses[]`, `files[]`, `password?` |
| `registered` | relay → client | `share_id`, `share_url` |
| `unregister` | client → relay | — |
| `resolve` | client → relay | `share_id`, `password?` |
| `resolved` | relay → client | `share_id`, `node_id`, `addresses[]`, `files[]` |
| `error` | relay → client | `code`, `message?` |

Nove messaggi al posto di diciassette. Il relay non manda mai messaggi non richiesti.

### 5.1 Ammissione: `challenge`, `hello`, `welcome`

1. Il relay manda `challenge` con `v: 2` e un `nonce` di 32 byte casuali in esadecimale.
2. Il client risponde entro 10 s con `hello`. `sig` è la firma ed25519, in esadecimale, fatta
   con la chiave dell'installazione sui byte UTF-8 di:

   ```
   droplink-remote/2 hello:<host del relay>:<nonce>
   ```

   L'host è quello a cui il client si è collegato. Il relay verifica usando il proprio host
   configurato, non l'intestazione `Host`: una firma chiesta da un altro relay non vale.

   `token`, se c'è, è l'ultimo `derp_token` che il client ha avuto da questo relay.
3. Se `v` è diverso da 2 il relay risponde `unsupported_version`; se la firma non verifica o il
   `node_id` è bloccato (§6), `auth_failed`. In tutti i casi chiude.
4. Il relay risponde `welcome` con il `derp_token` (§6): quello presentato, se è suo e di quel
   `node_id`, altrimenti uno nuovo. Da qui la connessione appartiene a quel `node_id`.
5. Il client salva il `derp_token`, uno per relay, e lo ripresenta a ogni `hello` successivo.

Non c'è nessun orario del client e nessun segreto condiviso.

`hello` è l'unico punto di ammissione: `register`, `resolve` e il DERP (§6) richiedono di
averlo superato. Un eventuale costo di ammissione futuro si aggiunge qui e solo qui.

### 5.2 `register`: pubblica o aggiorna lo share

`register` descrive lo stato completo dello share. È lo stesso messaggio per la prima
pubblicazione, la riconnessione, il cambio di indirizzi e il cambio di password.

- `addresses[]`: indirizzi diretti `ip:porta`, al massimo 32.
- `files[]`: `{id, name, size}`, al massimo 500. `id` è l'identificativo sul canale 4.
- `password`: stringa non vuota, oppure assente se lo share è libero. Una stringa vuota è
  `invalid_request`: non deve poter pubblicare per errore uno share libero.

Il relay cerca lo share attivo di quel `node_id`:
- se esiste e `share_id` lo nomina, lo aggiorna e lo lega a questa connessione;
- altrimenti chiude quello vecchio, se c'è, e ne crea uno con un codice nuovo.

Risponde `registered`. Il client capisce che il codice è cambiato confrontando `share_id`.
Se la password è cambiata, i token del browser di quello share decadono.

Dopo un cambio di password il mittente aspetta `registered` per 5 s; se non arriva chiude lo
share.

### 5.3 `unregister`

Chiude lo share della connessione. Nessuna risposta: il client chiude la connessione.

### 5.4 `resolve`

Restituisce la sessione dello share. Se lo share ha una password:
- senza `password`: `password_required`;
- con `password` sbagliata: `wrong_password`.

Prima della verifica il relay non rivela `node_id` né id dei file.

Sostituisce `GET /api/resolve` e `POST /api/verify`. Il ricevente è ora ammesso come
il mittente.

### 5.5 Vita della connessione e dello share

- Ping ogni 30 s da entrambi i lati.
- Una connessione senza share e senza messaggi da 120 s viene chiusa.
- Se la connessione cade senza `unregister`, lo share resta risolvibile e scaricabile per 60 s.
  Un `register` con quel `share_id` lo riprende.
- La chiusura di una connessione tocca lo share solo se lo share è ancora legato a quella
  connessione.
- Uno share dura al massimo 24 h.
- Un codice chiuso da `unregister`, sostituito o scaduto dopo la caduta risponde `gone` per
  300 s; poi `not_found`.

### 5.6 Riconnessione del mittente

Tre tentativi, dopo 2, 5 e 12 s. Ogni tentativo è: connessione, `hello`, `register` con il
`share_id` che aveva. Non esistono rami diversi per ripresa e nuova registrazione. Al cambio di
rete il mittente rimanda `register`.

## 6. Canale 3: DERP

Il relay ammette al DERP solo:
- chi presenta il `derp_token` ricevuto in `welcome`;
- il gateway.

Il token è `<nato>.<firma>`. `nato` è il momento della prima ammissione del nodo, in secondi
Unix. La firma è ed25519, in esadecimale, fatta con la chiave del gateway sui byte UTF-8 di:

```
droplink-remote/2 derp:<node_id>:<nato>
```

`nato` oggi non cambia nessun limite: registra da quando il relay conosce la chiave, perché una
regola futura possa usarlo senza aggiornare i client. Chi ripresenta il token in `hello` (§5.1)
lo riceve uguale; chi non lo presenta nasce in quel momento.

Il client non lo interpreta: lo passa a iroh come token del relay, che lo manda nell'intestazione
`Authorization: Bearer`. Il relay lo verifica dopo che iroh ha provato il possesso della chiave
di `node_id`, quindi un token copiato non serve a un altro nodo. Il relay non tiene nessun
elenco: il token vale anche dopo un riavvio.

Lo stesso token ammette ai certificati LAN (`/api/cert` e `/api/cert/handshake`). Il client lo
manda con il proprio `node_id` e con una firma della chiave dell'installazione sui byte UTF-8 di
`droplink-remote/2 lan-cert:<fp>`, dove `fp` è l'impronta SHA-256, in esadecimale, della chiave
del certificato. Formato e risposte: `docs/certificati-lan-via-relay.md`.

Per questo un client **deve** ricevere `welcome` prima di creare l'endpoint iroh.

Il token non scade. iroh 1.7 lo legge una volta sola, alla nascita dell'endpoint, e un mittente
tiene lo stesso endpoint per tutta la durata dello share: un token rinnovato non lo
raggiungerebbe. Per revocarli tutti si cambia la chiave del gateway; gli endpoint vivi perdono
allora il DERP alla prima riconnessione, finché lo share non riparte.

**Blocco.** Il relay rifiuta i `node_id` scritti, uno per riga, nel file dei bloccati
(`BLOCKED_FILE`, per default `~/.droplink-relay/blocked`): `hello` riceve `auth_failed` e il DERP
li respinge anche con un token valido. Il file è riletto a ogni ammissione, quindi una modifica
vale dalla connessione successiva: uno share già pubblicato resta raggiungibile finché la
connessione del mittente non cade.

Il DERP usato è sempre il relay che ha emesso il codice. Il mittente non lo dichiara e il
ricevente non lo prende dalla sessione.

## 7. Canale 2: HTTP, solo browser

| Rotta | Risposte |
|---|---|
| `GET /t/<CODICE>` | pagina dei file; modulo password se serve e manca il cookie; 404; 410 |
| `POST /t/<CODICE>/auth` | `{password}` → 204 con cookie; 401 `wrong_password`; 404 |
| `GET /t/<CODICE>/f/<id>` | 200/206 file; 401; 404; 410; 416; 502; 503; 504 |
| `GET /static/*`, `GET /health`, `GET /` | come oggi |

- **Cookie**: `dl=<token>; Path=/t/<CODICE>; HttpOnly; Secure; SameSite=Lax; Max-Age=3600`.
  Il token non compare mai in un URL. Uno share senza password non richiede token.
- Il file si chiede per `id`, non per posizione nell'elenco.
- Nessuna intestazione CORS: le pagine sono servite dalla stessa origine e i client nativi non
  usano HTTP.
- Il pulsante "apri nell'app" copia il frammento della pagina nel link `droplink://`.
- `Range` con un solo intervallo; 32 download insieme; 30 s per arrivare all'intestazione.
- Gli errori non HTML hanno corpo `{"code": "..."}` con i codici di §9.

### 7.1 Eccezione: iOS in background

iroh non sopravvive alla sospensione dell'app. Solo in quel caso l'app iOS continua il download
con `URLSession` su `GET /t/<CODICE>/f/<id>`, come un browser; per uno share con password
ottiene prima il cookie da `POST /t/<CODICE>/auth`.

## 8. Canale 4: QUIC `droplink/stream/1`

Invariato. Connessione iroh verso il `node_id` del mittente, uno stream bidirezionale per
richiesta.

Richiesta: `[u8 len][id: len byte][u64 BE offset][u64 BE end]`, poi chi chiede chiude il suo
lato. `id` è esadecimale, da 1 a 64 caratteri. `end` è esclusivo; `u64::MAX` vuol dire fino
alla fine.

Risposta: `[u8 status][u64 BE size]` e, con status 0, i byte `[offset, min(end, size))`.

| Status | Significato |
|---|---|
| 0 | OK |
| 1 | file non condiviso |
| 2 | intervallo non valido (`offset > size` o `end < offset`) |

Il mittente serve chiunque presenti un `id` valido: l'`id` (128 bit casuali, nuovo a ogni
condivisione) è la credenziale, e lo distribuisce il relay (§1). Se uno stream cade, il
mittente tiene il trasferimento in attesa di ripresa per 180 s.

## 9. Errori

Ogni errore ha un `code`; `message` è facoltativo e serve solo ai log.

| `code` | Dove | Significato |
|---|---|---|
| `unsupported_version` | `hello` | versione diversa da 2: l'app va aggiornata |
| `auth_failed` | `hello` | firma non valida o `hello` assente |
| `invalid_message` | ovunque | JSON non riconosciuto; la connessione resta aperta |
| `invalid_request` | `register`, `resolve` | campi fuori dai limiti |
| `too_many_files` | `register` | più di 500 file |
| `relay_busy` | `register`, apertura | limiti globali raggiunti |
| `rate_limited` | apertura, `resolve`, HTTP | limite per IP |
| `not_found` | `resolve`, HTTP | codice sconosciuto |
| `gone` | `resolve`, HTTP | share chiuso da poco |
| `password_required` | `resolve` | serve la password |
| `wrong_password` | `resolve`, HTTP | password sbagliata |
| `no_share` | `unregister` | la connessione non ha uno share |

`sender_mismatch` (§4.2) nasce nel client, non nel relay.

## 10. Password

- Viaggia dentro TLS dal mittente al relay (`register`) e da chi riceve al relay (`resolve`,
  `POST /t/<CODICE>/auth`).
- Il relay tiene solo in memoria `SHA-256(sale ‖ password)`, con un sale casuale per share, e
  confronta a tempo costante.
- La verifica la fa il relay (§1). Tentativi: 5 al minuto per IP, raffica 3.

## 11. Limiti e tempi

| Voce | Valore |
|---|---|
| Connessioni `/ws` per IP (IPv6 al /64) | 16 |
| Aperture di `/ws`, per IP | 1/s, raffica 10 |
| Tempo per `hello` | 10 s |
| `derp_token` | 256 caratteri |
| Share per `node_id` | 1 |
| File per share | 500 |
| Indirizzi per share | 32 |
| `resolve` senza password, per IP | 1/s, raffica 10 |
| `resolve` e `auth` con password, per IP | 5/min, raffica 3 |
| Pagina, per IP | 1/s, raffica 10 |
| Download via gateway, per IP | 2/s, raffica 30 |
| Download via gateway insieme | 32 |
| Attesa dopo la caduta della connessione | 60 s |
| Durata massima di uno share | 24 h |
| Risposta `gone` | 300 s |
| Token del browser | 3600 s |

## 12. Come si verifica

1. **Un crate**, `web-server/proto/`, importato dal core per percorso. Contiene: i messaggi
   come tipi `serde`, la stringa da firmare in `hello`, la lettura dell'input (§4.3), il
   formato del canale 4, i codici d'errore, i limiti di §11 e il relay predefinito. Core e relay
   non definiscono nulla di tutto questo altrove.
2. **Vettori di prova** nel crate, in JSON: per ogni messaggio il testo atteso; per `hello` una
   chiave di prova, un nonce e la firma attesa (ed25519 è deterministica); per l'input, testi e
   risultati; per il canale 4, i byte. Li esegue `cargo test` nel crate e può eseguirli
   chiunque scriva un altro client.
3. **Prova completa**: relay in modalità sviluppo più due core, dal `register` al file ricevuto,
   con e senza password, con caduta e ripresa.

Una modifica al protocollo cambia prima questo documento e i vettori, poi il codice. Una
modifica incompatibile cambia `v` e il prefisso `droplink-remote/2`.

## 13. Fuori da questa versione

Scelte lasciate fuori di proposito, con il punto in cui si aggancerebbero:

- **Costo di ammissione**: in `hello`. Una regola sull'anzianità della chiave tocca solo il
  relay, perché il `derp_token` porta già la data di nascita (§6). Un puzzle richiede codice
  nei client; una scadenza del token richiede che il client ricrei l'endpoint.
- **Password verificata dal mittente**, per togliere al relay il controllo degli accessi: una
  prova nella richiesta del canale 4. Richiede un limite ai tentativi nel mittente.
- **Codice digitato senza fiducia nel relay**: uno scambio PAKE e un codice più lungo.
