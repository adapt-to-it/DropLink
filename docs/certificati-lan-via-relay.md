# Decisione: certificato TLS per dispositivo emesso tramite il relay

Stato: decisa. Proposta del 21 ottobre 2026, decisioni del 9 e 10 novembre 2026.
Implementazione del relay: `web-server/src/bin/lan-cert/`, guida operativa `web-server/docs/lan-cert.md`.

## Contesto

Sulla LAN ogni app DropLink serve la web UI e i file via HTTP semplice, e parla QUIC con
gli altri peer usando un certificato autofirmato (`core/src/cert.rs`, verifica TOFU sul
fingerprint `cert_fp`). Il browser non si fida di quel certificato, quindi:

- la pagina servita dal dispositivo non è un contesto sicuro;
- il browser non può usare WebTransport (QUIC) verso il dispositivo;
- le API che scrivono su disco senza passare dalla memoria, come `showSaveFilePicker` e
  `FileSystemWritableFileStream`, non sono disponibili.

L'idea di partenza è un container accanto al relay (`share.droplnk.app`) che gestisce un
dominio e consegna alle app certificati validi su richiesta. Il browser apre un nome
pubblico che risolve nell'IP LAN del dispositivo, con un certificato valido. Plex usa lo
stesso schema con `*.plex.direct`.

## Obiettivi

1. Contesto sicuro nel browser per i trasferimenti LAN: scrittura diretta su disco per file
   da GB.
2. Trasferimento in parallelo dal browser, se serve per la velocità.
3. Nessuna azione dell'utente: niente CA da installare, niente avvisi del browser.

## Cosa dicono le misure del 21/10

Misure con la feature `dev-tuning`, link Mac Wi-Fi e PC Ethernet:

| Verso | DropLink QUIC | TCP 1 flusso | TCP 4 flussi |
|---|---|---|---|
| Win→Mac | 84 MB/s | 91-96 MB/s | 103 MB/s |
| Mac→Win | 52-60 MB/s | 5 oppure 75 MB/s | 76-90 MB/s |

Con 4 connessioni TCP il parallelismo raggiunge o supera QUIC. Un browser apre fino a 6
connessioni HTTP/1.1 verso lo stesso host. Il server del core gestisce già i download a
intervalli (`is_shared_range` in `core/src/server.rs`), ma la web UI non li usa.
Per la sola velocità quindi QUIC non serve: bastano richieste `Range` in parallelo
sull'HTTP attuale. Il motivo forte per HTTPS resta l'obiettivo 1.

## Proposta

### Nomi

- La sottozona `lan.droplnk.net` (`<ZONE>`) è delegata con NS al DNS del relay,
  `ns1.droplnk.net`.
- `droplnk.net` è un dominio registrato dedicato, separato da `droplnk.app`: protegge il
  dominio principale dai limiti di emissione, da una revoca e dalle blocklist. Serve perché
  il DNS risponde anche agli IPv6 globali, quindi un titolare di slot può servire un sito
  pubblico sotto la zona. Il relay può bloccare uno slot (`LAN_BLOCKED_SLOTS`).
- Il relay assegna a ogni chiave uno **slot** riusabile, preso da un pool: 10 caratteri casuali
  in base32 minuscolo. Lo slot non deriva dalla chiave.
- Ogni dispositivo riceve un certificato wildcard `*.<slot>.<ZONE>`.
- L'IP LAN sta nell'etichetta più a sinistra: `192-168-1-49.<slot>.<ZONE>`.
  IPv6 con lo stesso schema, `:` sostituito da `-`. Se l'IP cambia, il certificato resta
  valido perché è wildcard.

### Pool di slot

Let's Encrypt tratta come rinnovo un ordine con lo stesso insieme di nomi, senza guardare la
chiave, e i rinnovi non contano nel limite di 50 certificati a settimana per dominio. Un nome
derivato dalla chiave consumerebbe budget per ogni installazione. Uno slot riusato lo consuma
solo quando il pool cresce.

- Una chiave con uno slot assegnato riceve sempre lo stesso.
- Una chiave nuova riceve dall'handshake un candidato prenotato per 10 minuti: uno slot libero
  o, se non ce ne sono, un nome nuovo. Lo slot diventa assegnato, e un nome nuovo conta nel
  tetto settimanale, solo dopo un'emissione riuscita con una CSR firmata da quella chiave.
- Uno slot torna libero solo quando il suo ultimo certificato è scaduto da almeno 7 giorni e
  2 ore (Let's Encrypt retrodata `not_before` di un'ora): il vecchio proprietario non ha più un
  certificato valido per quel nome. Se l'esito di un ordine è incerto, vale la durata massima
  del profilo. Quando lo slot passa a
  un'altra chiave, la vecchia associazione si chiude.
- I certificati durano 6 giorni (profilo ACME `shortlived`). Così uno slot abbandonato torna
  libero in circa due settimane, e un certificato rubato vale pochi giorni.

### DNS

Un server DNS autorevole nel container `lan-cert` risponde a:

- `A`/`AAAA` per `<ip>.<slot>.<ZONE>`: risponde con l'IP scritto nel nome, senza stato.
  Per IPv4 risponde solo con IP privati (RFC 1918, link-local). Per IPv6 risponde con ULA,
  link-local e globali unicast (`2000::/3`): molti router (per esempio dnsmasq con protezione
  dal DNS rebinding) scartano gli `A` privati ma lasciano passare gli `AAAA`, e un host spesso
  ha solo un IPv6 globale. Compromesso: un nome della zona può puntare a un host IPv6
  pubblico qualsiasi. Chi ottiene uno slot può quindi servire su Internet, da un proprio host
  IPv6, un sito HTTPS valido sotto `<ZONE>`: un abuso (phishing) può far finire il dominio
  nelle blocklist dei browser.
- `TXT` per `_acme-challenge.<slot>.<ZONE>`: il valore della verifica DNS-01 in corso.
- `CAA` all'apice (RFC 8657): solo l'account ACME del relay e solo DNS-01.

Scelta: un piccolo server in Rust nel crate del relay. CoreDNS più `acme-dns` aggiungeva due
servizi, e il codice per la CSR e per l'ordine ACME serviva comunque.

### Emissione con CSR

La chiave privata non lascia mai il dispositivo.

1. L'app chiede lo slot: `POST /api/cert/handshake` con la propria SPKI. Il relay risponde
   `{zone, slot}`, sempre lo stesso per la stessa chiave.
2. L'app genera una CSR per `*.<slot>.<ZONE>` e la manda: `POST /api/cert`.
3. Il relay verifica la firma della CSR e che lo slot sia assegnato a quella chiave. Altrimenti
   risponde 409 con i valori corretti, e l'app ripete l'handshake.
4. Il relay fa l'ordine ACME, pubblica il `TXT` della verifica e restituisce la catena.
5. L'app usa il certificato per HTTPS e HTTP/3 sulla LAN e lo rinnova quando resta meno di
   metà della durata.

Le due richieste portano la prova di ammissione al relay:

```
Authorization: DropLink <node_id> <token> <firma>
```

- `token`: quello ricevuto in `welcome` (`docs/protocollo-remoto.md` §6). L'app usa quello
  salvato; se non ne ha, si fa ammettere dal relay prima dell'handshake.
- `firma`: ed25519 in esadecimale, della chiave dell'installazione su
  `droplink-remote/2 lan-cert:<fp>`. `fp` è l'impronta SHA-256, in esadecimale, della SPKI della
  chiave del certificato: la prova vale solo per quella chiave.

Senza prova valida il relay risponde 401. L'app allora toglie il token salvato, e al tentativo
successivo si fa riammettere.

La chiave è la stessa del certificato QUIC attuale, che serve già da identità del dispositivo
con `cert_fp`.

### Ripiego

Se il nome non risolve o la connessione HTTPS fallisce, la web UI resta disponibile via
`http://<ip>:<porta>` come oggi, senza scrittura diretta su disco.

## Rischi e limiti

### Chiave wildcard condivisa: scartata

Mettere la stessa chiave di `*.lan.droplnk.net` in tutte le app la rende di fatto pubblica.
Chiunque la estrae dal binario può intercettare il traffico di ogni dispositivo. Le
regole delle CA impongono la revoca di una chiave compromessa: la revoca blocca tutti
gli utenti in un colpo solo. Per questo la proposta usa un certificato per dispositivo.

### Limiti di Let's Encrypt

Fonte: [Let's Encrypt, Rate Limits](https://letsencrypt.org/docs/rate-limits/).

- 50 certificati ogni 7 giorni per dominio registrato, contati su tutti gli account.
  Il budget si ricarica di circa un certificato ogni 202 minuti. Esistono deroghe su
  richiesta.
- 5 certificati ogni 7 giorni per lo stesso insieme di nomi, senza deroghe.
- 5 validazioni fallite per nome ogni ora per account.

Il dominio registrato si calcola con la Public Suffix List. Con un certificato per
dispositivo, 50 a settimana bastano solo per i test. Le strade sono tre:

1. Chiedere a Let's Encrypt una deroga per il dominio dedicato.
2. Inserire `lan.droplnk.net` nella Public Suffix List. Ogni `<slot>.<ZONE>` diventa un
   dominio registrato con un budget proprio. L'inserimento richiede settimane e ha effetti
   collaterali sui cookie, che qui non servono. Da verificare i requisiti attuali.
3. Usare un'altra CA ACME o un accordo con una CA a pagamento, come Plex con DigiCert.

I rinnovi non contano nel limite di 50: da qui il pool di slot. Il limite di 5 certificati a
settimana per lo stesso insieme di nomi resta, e un rinnovo ogni 4 giorni ne usa 2.

### Abuso dell'endpoint di emissione

Chiunque può generare chiavi e chiedere slot, consumando il budget del dominio.
Contromisure:

- l'handshake prenota soltanto: lo slot si assegna, e conta nel tetto, solo dopo un'emissione
  con una CSR firmata dalla chiave;
- il relay rifiuta prima dell'ordine le CSR che Let's Encrypt non accetterebbe (chiave non
  P-256, SAN diverso, firma non valida), e il tetto globale non conta gli ordini falliti prima
  della finalizzazione;
- limite per IP sorgente sulle prenotazioni nuove (gli handshake idempotenti non contano) e
  sugli ordini;
- tetto agli slot nuovi per settimana, sotto il limite di Let's Encrypt;
- un certificato attivo per slot: le richieste ripetute restituiscono quello in cache;
- handshake ed emissione chiedono la prova di ammissione al relay: chi chiede è una chiave
  che il relay ha ammesso. Nessuna regola usa ancora quella chiave o la sua anzianità;
- in futuro: attestazione dell'app (App Attest su Apple, Play Integrity su Android).

Rischio che resta: chi genera molte chiavi e completa davvero le emissioni consuma il tetto
settimanale e quindi il budget di Let's Encrypt. Le chiavi costano poco e la firma prova solo
il possesso della chiave, non che il client sia un'app DropLink. La contromisura è
l'attestazione dell'app, non ancora implementata.

La prova di ammissione non cambia questo rischio: anche la chiave dell'installazione costa
poco.

### Modello di minaccia

Il bene da proteggere è l'**integrità** della tabella slot → chiave. Chi la modifica ottiene un
certificato valido per il nome di un altro dispositivo e può impersonarlo sulla sua LAN. La
riservatezza conta poco: i nomi finiscono comunque nei log Certificate Transparency.

Cosa protegge la tabella:

- cambia solo dentro `lan-cert`, con handshake ed emissione; non esistono API di scrittura né
  porte di amministrazione;
- il volume `/data` è montato solo in `lan-cert`, con file 0600; l'account ACME sta lì o in un
  docker secret e non finisce nei log;
- container non root, filesystem in sola lettura, nessuna capability, `no-new-privileges`, rete
  condivisa solo con il reverse proxy;
- uno slot passa a un'altra chiave solo 7 giorni dopo la scadenza dell'ultimo certificato;
- log di audit append-only per assegnazioni, riassegnazioni ed emissioni;
- CAA RFC 8657 sul dominio padre e sulla sottozona: nessun altro account ACME e nessun altro
  metodo di validazione può emettere per la zona, anche controllando un server web o un
  resolver lungo il percorso.

Il rilevamento è un monitor esterno in GitHub Actions. Ogni certificato pubblico per la zona
finisce nei log Certificate Transparency: il monitor li legge e verifica le regole del pool
senza usare la tabella del relay. Copre un bug dell'emissione, un account ACME usato altrove,
un errore della CA e anche un relay compromesso. Il relay non ha un controllo CT proprio:
un relay compromesso lo spegnerebbe, e un relay sano non ne ha bisogno.

### DNS rebinding

Molti router bloccano i nomi pubblici che risolvono in IP privati. Succede con Fritz!Box,
con OpenWrt e pfSense nella configurazione predefinita, e con alcuni DNS degli operatori.
Su quelle reti il nome non risolve. Plex ha lo stesso problema con `plex.direct`
([forum Plex](https://forums.plex.tv/t/dns-rebind-protection-detected/149923)).
Il ripiego HTTP resta quindi obbligatorio, e l'app deve rilevare il caso e mostrarlo.

### Browser

- Chrome chiede un permesso quando una pagina pubblica contatta un IP privato
  ([Local Network Access](https://developer.chrome.com/blog/local-network-access)).
  Nella proposta la pagina è servita dal dispositivo stesso, quindi le richieste restano
  sulla stessa origine. Da verificare quando l'implementazione è pronta.
- WebTransport è Baseline dal 2026 secondo MDN. Safari lo supporta dalla 26.4.

### Dipendenza dal relay

Senza rete internet il dispositivo non ottiene né rinnova il certificato. La LAN funziona
comunque col ripiego HTTP. Un certificato emesso resta valido fino alla scadenza anche
offline.

## Alternative

| Alternativa | Contesto sicuro | Costo | Esito |
|---|---|---|---|
| A. HTTP attuale + richieste `Range` in parallelo | no | basso: solo web UI | da provare per prima, copre la velocità |
| B. WebTransport con `serverCertificateHashes` | solo se la pagina è già HTTPS | medio | vedi sotto |
| C. Certificato per dispositivo via relay (proposta) | sì | alto: DNS, ACME, endpoint, rinnovi | da fare se serve l'obiettivo 1 |
| D. Chiave wildcard condivisa nelle app | sì | basso | scartata: revoca certa |
| E. CA locale installata dall'utente | sì | basso per noi | scartata: viola l'obiettivo 3 |
| F. Accordo con una CA a pagamento | sì | economico | da valutare con molti utenti |

**B in dettaglio.** WebTransport accetta un certificato autofirmato se la pagina ne
conosce l'hash (`serverCertificateHashes`): ECDSA, durata massima 14 giorni, nessun
dominio. Secondo [caniuse](https://caniuse.com/mdn-api_webtransport_webtransport_options_servercertificatehashes_parameter)
funziona su Chrome, Firefox e Safari 26.4+. Il limite: la pagina deve essere già in un
contesto sicuro. Dovrebbe quindi arrivare da `https://share.droplnk.app`, e così attiva
il permesso Local Network Access di Chrome. Inoltre B dà QUIC ma non rende sicura la
pagina servita dal dispositivo. Da verificare con un prototipo se il permesso si applica
a WebTransport.

## Raccomandazione

1. Fare prima A: la web UI scarica a intervalli con 4-6 richieste `Range` in parallelo.
   Misurare Mac→Win e Win→Mac contro le velocità della tabella.
2. Decidere se la scrittura diretta su disco (obiettivo 1) è un requisito. Se non lo è,
   fermarsi ad A.
3. Se lo è, fare C con un dominio dedicato e la CSR, e chiedere a Let's Encrypt la deroga o
   avviare l'inserimento nella Public Suffix List prima di scrivere codice, perché
   richiedono tempo.

## Domande aperte

- Nome del dominio dedicato.
- I rinnovi contano nel limite di 50 certificati?
- Il permesso Local Network Access di Chrome si applica a WebTransport?
- Quale percentuale di utenti ha un router che blocca il rebinding? Si misura con un
  test di risoluzione nell'app, prima di costruire tutto il resto.
