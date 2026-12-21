# Monitor CT dei certificati LAN

Il relay possiede la chiave dell'account ACME e il DNS della sottozona LAN. Chi compromette il relay può quindi emettere un certificato per qualsiasi slot. Il monitor non legge nulla dal relay: verifica le regole sui log Certificate Transparency pubblici, dove finisce ogni certificato emesso da Let's Encrypt.

Design dei certificati: [certificati-lan-via-relay.md](certificati-lan-via-relay.md).

## Come funziona

- Il workflow `.github/workflows/ct-monitor.yml` gira ogni ora e su richiesta (`workflow_dispatch`). Sulle PR che toccano il monitor esegue anche i test.
- Il job gira su `ubuntu-latest`: con il repo pubblico i minuti Actions sono gratuiti.
- Lo script `.github/ct-monitor/ct_monitor.py` legge da Cert Spotter (`/v1/issuances` con `include_subdomains`) le emissioni nuove per la zona e i suoi sottodomini.
- Lo stato (`ct-state.json`) vive in `actions/cache`. Contiene l'ultimo id letto e, per ogni slot, l'intervallo di validità di ogni chiave pubblica vista. Una chiave esce dallo stato 14 giorni dopo la scadenza del suo ultimo certificato.
- A ogni violazione lo script apre una issue con slot, fingerprint SHA-256 delle chiavi, date e link a crt.sh. Il titolo identifica la violazione: se esiste già una issue con lo stesso titolo, aperta o chiusa, lo script non ne apre un'altra.

## Cosa rileva

- Un certificato con un SAN diverso da un unico `*.<slot>.<zone>`, con `slot` di 10 caratteri base32 minuscolo (`a-z`, `2-7`). Copre anche il nome della zona e i nomi senza wildcard.
- Un certificato con emittente diverso da `O=Let's Encrypt`. Anche i certificati di LE staging, se compaiono nei log indicizzati, contano come violazione.
- Due chiavi pubbliche diverse sullo stesso slot con validità a meno di 7 giorni l'una dall'altra. Copre l'attacco principale: un relay compromesso che emette un certificato per lo slot di un dispositivo attivo. La regola vale anche se Cert Spotter scopre i due certificati in ordine inverso.
  La regola è rigida: il `not_before` del certificato nuovo deve essere almeno 7 giorni dopo il `not_after` della chiave precedente. Let's Encrypt retrodata `not_before` di un'ora, quindi il relay libera uno slot solo 7 giorni e 2 ore dopo la scadenza (`FREE_AFTER`, PR #143). Se il relay accorcia `FREE_AFTER` sotto 7 giorni e 1 ora, il monitor segnala falsi positivi.

## Cosa non rileva

- Certificati che non finiscono nei log CT. Let's Encrypt li registra tutti, e i browser rifiutano i certificati senza SCT. Un'altra CA compromessa che emette fuori dai log resta invisibile, come per qualsiasi monitor CT.
- Il furto della chiave privata di un dispositivo: il certificato emesso per quella chiave è legittimo per le regole.
- Un relay compromesso che assegna a un dispositivo uno slot libero da più di 7 giorni: per i log è un riuso regolare.
- L'uso del certificato: il monitor vede le emissioni, non chi presenta il certificato in rete.
- Il ritorno di una chiave già vista su uno slot dopo che lo slot è passato a un'altra chiave. Il relay assegna slot casuali, quindi il caso non si presenta. Se si presenta, il monitor lo segnala come violazione.

Se la cache scade (7 giorni senza accessi) o GitHub la elimina, il monitor riparte dai certificati non ancora scaduti. Perde lo storico delle chiavi già scadute: per una settimana un riuso troppo rapido di quegli slot non risulta.

## Limiti di Cert Spotter

Senza API key valgono i limiti del piano gratuito: 10 query full-domain all'ora (ogni pagina da 100 emissioni conta come una query). Senza key il limite vale per IP. Il secret `CERTSPOTTER_KEY` è consigliato: crea un account SSLMate gratuito e salva la API key nel secret.

Se Cert Spotter risponde 429 dopo almeno una pagina, lo script salva il punto raggiunto e riprende al giro successivo. Se risponde 429 prima di qualsiasi pagina, lo script conta il giro nello stato (`blocked`). Dal terzo giro consecutivo il job fallisce e il workflow diventa rosso, perché il monitor non vede più i log. Il primo giro con dati azzera il contatore.

## Configurazione

1. In GitHub, apri Settings → Secrets and variables → Actions → Variables.
2. Crea la repository variable `LAN_ZONE` con la zona dei certificati, per esempio `lan.example.net`, senza `*.` e senza punto finale.
3. Consigliato: crea il secret `CERTSPOTTER_KEY` con la API key SSLMate.
4. Avvia il workflow da Actions → CT monitor → Run workflow e controlla il log: riporta quante emissioni ha letto.

Se `LAN_ZONE` è vuota, il workflow termina con successo senza controlli. Se la zona cambia, lo script riparte da zero con uno stato nuovo.

Prova in locale, senza aprire issue:

```bash
LAN_ZONE=eff.org DRY_RUN=1 CT_STATE=/tmp/ct-state.json python3 .github/ct-monitor/ct_monitor.py
```

Su un dominio che non segue lo schema degli slot, ogni certificato risulta come SAN fuori schema: la prova serve solo a verificare lettura e paginazione.
