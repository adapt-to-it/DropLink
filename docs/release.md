# Build e rilascio sugli store

Procedura per pubblicare una versione di DropLink su App Store, Microsoft Store, Google Play e nelle release GitHub (Linux e APK Android).
Stato verificato con la 3.0.0, novembre 2026.

## Riepilogo

| Piattaforma | Dove gira | Tag con trattino (`v3.0.0-rc1`) | Tag senza trattino (`v3.0.0`) |
|---|---|---|---|
| iOS e macOS | runner GitHub `macos-26` | TestFlight | TestFlight |
| Windows | runner GitHub `windows-latest` | package flight dei tester | canale pubblico |
| Android | runner GitHub `ubuntu-latest` | test interno in bozza, APK nella pre-release GitHub | test interno in bozza, APK nella release GitHub |
| Linux | runner GitHub `ubuntu-22.04` | pre-release GitHub | release GitHub |

Il workflow è `.github/workflows/release.yml` e si avvia a mano su un tag `v*`. Il campo
`platforms` sceglie le piattaforme (`ios macos windows android linux`, di default tutte). La versione è il nome del tag senza la `v`. Gli store accettano solo numeri: per
Apple e Windows il suffisso dopo il trattino viene tolto (`v3.0.2-rc1` diventa `3.0.2`). Apple e Android vanno comunque sui canali
di test: la pubblicazione resta manuale dalle console.

```bash
git tag v3.0.0-rc1 && git push origin v3.0.0-rc1
gh workflow run release.yml --ref v3.0.0-rc1                                # tutte
gh workflow run release.yml --ref v3.0.0-rc1 -f platforms="windows linux"   # solo alcune
```

Lo stesso avvio è in Actions → Release → Run workflow, scegliendo il tag. Il push del tag da solo non
avvia nulla. Una piattaforma esclusa può uscire dopo, con lo stesso tag.

Se un job fallisce, rilancia solo quello da GitHub (Re-run failed jobs): una nuova build con la
stessa versione verrebbe rifiutata dagli store.
Il workflow esegue un run alla volta (`concurrency: release`): un secondo run aspetta il primo,
un terzo annulla quello in attesa. Metti quindi le piattaforme in un solo avvio.
Tutti i job usano l'environment `release`: i secret stanno lì e ogni run aspetta
l'approvazione del proprietario (Settings → Environments → release → Required reviewers).
L'avvio crea quindi solo un run in attesa, non un rilascio.

Il tag va messo su un commit di `main`.

## CI

`.github/workflows/build.yml` lavora in due livelli:
- sulle PR, solo `cargo test` del core: pochi minuti;
- a ogni push su `main`, quindi dopo ogni merge, i test e la build completa senza firma di tutte
  le piattaforme, con gli stessi script della release. Parte anche a mano (Actions → Build).

Solo `main` salva la cache Rust e Gradle. La release la legge con le stesse chiavi (`shared-key`):
se ne cambi una, cambiala in entrambi i workflow. Se il tag è su un commit appena compilato su
`main`, la release riusa quasi tutto e resta solo l'ottimizzazione finale del core (LTO). Se la
cache manca o è scaduta (GitHub la elimina dopo 7 giorni senza uso), la release compila da zero.
Per un rilascio veloce, metti il tag quando la build su `main` è finita.

## iOS e macOS

Il job gira su `macos-26`, iOS e macOS in parallelo. iOS: build del core Rust e `xcodebuild
archive`. macOS: `desktop/build-mac.sh` compila l'app Tauri e la mette in un archivio Xcode.
Entrambi finiscono con l'export e l'upload (`ios/ExportOptions.plist`).

Firma, nell'environment `release`:

| Nome | Tipo | Contenuto |
|---|---|---|
| `APPLE_CERTS_P12` | secret | `.p12` in base64 con le identità Apple Development, Apple Distribution e Mac Installer Distribution, esportate insieme dal Portachiavi |
| `APPLE_CERTS_PASSWORD` | secret | password del `.p12` |
| `ASC_KEY_P8` | secret | testo della chiave API di App Store Connect (`AuthKey_<id>.p8`) |
| `ASC_KEY_ID`, `ASC_ISSUER_ID` | variabili | ID della chiave e Issuer ID, da App Store Connect → Utenti e accesso → Integrazioni |

Il job importa i certificati in un portachiavi temporaneo. Con la chiave API `xcodebuild` crea i
profili e carica la build. Se un certificato scade, rigenera il `.p12` e aggiorna il secret.

- Il numero di build deriva dall'ora. Puoi caricare più build per la stessa versione.
- Il gruppo TestFlight interno "Alpha" riceve ogni build in automatico.
- Il gruppo esterno "Beta" riceve una build solo se la aggiungi e passa la Beta App Review.
- Per pubblicare, crea la versione su App Store Connect, associa la build e inviala alla revisione.

## Windows

Il job compila l'MSIX con `desktop/build-msix.sh`, lo salva come artifact `msix` e lo pubblica
con `msstore publish`. Durata: circa 30 minuti.

Variabili e secret dell'environment `release`: `AZURE_AD_TENANT_ID`, `AZURE_AD_CLIENT_ID`,
`MSSTORE_SELLER_ID`, `MSSTORE_PRODUCT_ID`, `MSSTORE_FLIGHT_ID`, `AZURE_AD_CLIENT_SECRET`.
Sul Mac la CLI `msstore` non è configurata: le credenziali stanno solo su GitHub.

### Package flight, per i tester

Di default la submission va al flight indicato dalla variabile `MSSTORE_FLIGHT_ID`.

### Canale pubblico

Con un tag senza trattino la submission va alla certificazione del canale pubblico. Dopo l'approvazione
la ricevono tutti gli utenti.

- I tester sono gli account Microsoft del gruppo assegnato al flight. Dopo la certificazione, lo
  Store consegna loro il pacchetto dalla normale pagina dell'app.
- Crea il flight via API, non dal Partner Center:
  `msstore flights create <ProductId> "<nome>" -g <GroupId>`.
  La CLI gestisce solo le submission create via API. Su un flight creato dal Partner Center
  `msstore publish` e `msstore flights submission delete` falliscono.
- Per rimuovere un flight creato dal Partner Center usa il link "Delete" nella pagina del
  flight. Il link elimina l'intero flight.
- Il Partner Center non mostra l'ID del flight. Lo riporta `msstore flights list <ProductId>`.
- Il gruppo tester si crea nel Partner Center.
- Stato al 13/11/2026: prodotto `9NDJB6T120SD`, gruppo "Tester" `1152921504607280733`,
  flight "Test 3.0.1" `3d8ea01d-9d60-4fc4-8a1b-93b4539830a7`, creato via API.
  Il flight precedente `46a5a84d-…` non esiste più.
- Se `msstore publish -f` fallisce con `MSStoreHttpException` in `GetFlightAsync`, il flight
  non esiste. Verifica con `msstore flights list` e ricrealo con `msstore flights create`.
- Lo Store identifica un pacchetto dalla versione, su tutti i canali. Se una submission,
  pubblica o di flight, contiene già la `X.Y.Z`, un pacchetto diverso con la stessa versione
  fallisce al commit con `InvalidParameterValue`. Per ricaricare un pacchetto modificato
  incrementa la versione: la quarta cifra resta `0`, quindi cambia `Z`.
  La `3.0.0` è occupata dalla submission pubblica dell'11/11/2026, la `3.0.1` dalla submission
  del flight del 13/11/2026: la prossima versione Windows è la `3.0.2`. Eliminare la submission
  non libera la versione in modo affidabile.
- Un dispositivo riceve un aggiornamento solo se la versione è più alta. Dopo i test, la
  submission pubblica riusa il pacchetto del flight dal Partner Center, senza nuovo upload.

Per eseguire un comando `msstore` di servizio, sostituisci il passo di pubblicazione su un
branch temporaneo e avvia il workflow con `--ref <branch>`. Elimina il branch alla fine.

## Android

Il job compila il core Rust con `scripts/build-android.sh`, poi `deploy-android-internal.sh`
esegue `:app:publishReleaseBundle`: firma l'AAB e lo carica sul track `internal` come bozza.

Secret e variabili dell'environment `release`:

| Nome | Tipo | Contenuto |
|---|---|---|
| `PLAY_SA_JSON` | secret | JSON del service account di Play Console |
| `ANDROID_KEYSTORE_BASE64` | secret | upload keystore `.jks` in base64 |
| `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_PASSWORD` | secret | password del keystore e della chiave |
| `ANDROID_KEY_ALIAS` | variabile | alias della chiave |

- `versionName` viene dal tag; senza tag vale quello in `android/app/build.gradle.kts`. Il plugin legge l'ultimo `versionCode`
  da Play e aggiunge 1.
- `scripts/download-play-apk.sh` scarica da Play l'APK universale della build appena caricata, che va
  nella release GitHub. È firmato da Play: chi lo installa può aggiornare dallo store e viceversa.
  Non pubblicare un APK firmato con la upload key: avrebbe un'altra firma.
- La bozza eredita le note di rilascio precedenti. Aggiornale e promuovi la bozza dalla
  Play Console: i tester la ricevono solo dopo la promozione.
- Lo script funziona anche dal Mac, con i secret in `~/.config/droplink-deploy/deploy.env`.

## Linux

Il job compila con `scripts/build-linux.sh` i pacchetti deb, rpm e AppImage. Il job `github`,
quando le piattaforme scelte tra Linux e Android sono riuscite, crea la release `v<versione>`, se manca, e allega i pacchetti e l'APK. Con un tag con trattino è una pre-release. La versione
dei pacchetti viene dal tag, scritta in `tauri.conf.json` prima della build.
Se un file con lo stesso nome è già nella release, il job fallisce: eliminalo o usa un'altra versione.

## Verifiche dopo il rilascio

- GitHub: `gh run view <id>` riporta `success` per ogni job.
- Apple: le build compaiono in TestFlight con stato valido dopo l'elaborazione.
- Windows: `msstore flights list` o il Partner Center riportano la submission in certificazione.
- Android: la Play Console riporta la bozza sul test interno con il `versionCode` nuovo.
- Linux: la release `v<versione>` su GitHub contiene i file delle piattaforme scelte: deb, rpm, AppImage, APK.
