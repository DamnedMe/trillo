# Trillo

App leggera per la messaggistica del team, con chiamate audio e video cifrate end-to-end.
Scritta in Rust, interfaccia in [Slint](https://slint.dev). Gira su Windows 11 e Linux (Wayland e PipeWire),
e sul telefono come web app (iPhone e Android).

> Stato: **versione 0.11.** Chat, chiamate, calendario, installer, aggiornamenti automatici e
> telefono sono pronti; le novità di ogni versione sono in [`NOVITA.txt`](NOVITA.txt).

![Trillo sul PC: la chat di un gruppo con file, messaggio vocale e sondaggio, e i widget a destra](docs/immagini/schermate/chat-chiaro.png)

## Schermate

Schermate vere dell'app, scattate su un server di prova con colleghi inventati.

| | |
|---|---|
| ![La stessa chat con il tema scuro](docs/immagini/schermate/chat-scuro.png) | ![Il calendario della settimana con le riunioni del team](docs/immagini/schermate/calendario-scuro.png) |
| **Tema scuro**: la chat del gruppo, con la riunione in arrivo e il sondaggio nei widget | **Calendario**: la settimana con le riunioni, la prossima e quelle in programma |
| ![Una videochiamata con cinque persone in griglia](docs/immagini/schermate/chiamata.png) | ![La web app sul telefono: l'elenco delle chat e la chat del gruppo](docs/immagini/schermate/telefono.png) |
| **Videochiamata**: la demo con quattro colleghi simulati (`trillo --demo`) | **Telefono**: l'elenco delle chat con un trillo appena arrivato, e la chat del gruppo |

## Cosa fa

- Chat singole e di gruppo cifrate end-to-end con MLS: file, inoltro, risposte, modifica ed eliminazione, reazioni, sondaggi, messaggi vocali.
- Il gruppo "Team" con tutti, creato dal primo che entra: chi si registra dopo viene aggiunto da solo.
- Chiamate e videochiamate da ogni chat, cifrate con la chiave del gruppo (nessuna frase segreta da scambiarsi).
- Il trillo: fa vibrare la finestra del collega, con un limite per non esagerare.
- Calendario con vista giorno, settimana e mese; "Programma riunione" mostra chi è già occupato e propone orari liberi.
  Le riunioni viaggiano come messaggi cifrati nella chat degli invitati, con risposte (partecipo, forse, no), promemoria con trillo ed "Entra".
- Emoji a colori uguali su Windows e Linux, con selettore e ricerca in italiano.
- Adesivi: descrivi un'idea e Nano Banana di Google la disegna. Ognuno usa la propria chiave di Google, con una
  guida dentro l'app; generare un adesivo costa qualche centesimo a chi ha messo la chiave, inviarlo è gratis
  ([ADR 012](docs/adr/012-adesivi.md)).
- Stato di presenza scelto a mano, notifiche del sistema, tema chiaro e scuro.
- Agenti di intelligenza artificiale (Claude Code, Codex, Cursor, VS Code…) collegati via MCP: leggono le chat
  che scegli e propongono messaggi, reazioni, sondaggi e riunioni, che invii tu con un clic
  ([ADR 020](docs/adr/020-agenti-mcp.md)).
- Sul telefono la stessa chat come web app, con chiamate, calendario e notifiche: si collega al PC con un codice QR,
  e su Android c'è anche l'APK ([ADR 013](docs/adr/013-telefono.md), [ADR 016](docs/adr/016-android.md)).

## Struttura

| Cartella | Contenuto |
|---|---|
| `crates/trillo-protocol` | Tipi condivisi tra client e server (richieste, presenza) |
| `crates/trillo-crypto` | MLS (OpenMLS), cifratura dei file, chiavi delle chiamate |
| `crates/trillo-core` | Logica dell'app senza interfaccia: account, gruppi, archivio locale, calendario, trilli |
| `crates/trillo-media` | Webcam, condivisione schermo, collegamento a LiveKit, demo locale |
| `crates/trillo-tokens` | Controllo delle richieste e token di chiamata (usato da server e Worker) |
| `crates/trillo-update` | Aggiornamenti automatici: manifesto firmato e strumento di rilascio per la CI |
| `crates/trillo-stickers` | Adesivi: richiesta a Nano Banana (API di Google), ritaglio dello sfondo, controllo dei PNG |
| `crates/trillo-push` | Notifiche web: cifratura per il browser del telefono (RFC 8291), lasciapassare del server (RFC 8292), testo della notifica |
| `crates/trillo-mcp` | Server MCP sul PC per gli agenti: strumenti, permessi, proposte da rivedere ([ADR 020](docs/adr/020-agenti-mcp.md)) |
| `crates/trillo-web` | Il motore per il browser: `trillo-core` compilato in WebAssembly, per la web app del telefono |
| `web/` | La web app per telefono (TypeScript, Preact, Vite): chat con file, vocali, sondaggi e riunioni, chiamate audio e video, calendario, stato, dispositivi, notifiche, icona sulla Home; "Verifica del telefono" a `/?verifica` |
| `android/` | Trillo per Android: un APK senza codice che apre la web app a tutto schermo ([ADR 016](docs/adr/016-android.md)) |
| `apps/trillo-desktop` | L'app (binario `trillo`) |
| `apps/trillo-installer` | L'installer per Windows e Linux (binario `trillo-setup`) |
| `apps/trillo-server` | Server per lo sviluppo locale (binario `trillo-server`) |
| `apps/trillo-worker` | Il server del team su Cloudflare Workers |
| `tools/` | Strumenti per chi sviluppa: elenco delle emoji, finto servizio di Google per gli adesivi |
| `vendor/` | Codice di terzi tenuto nel repository (ognuno con il suo `NOTICE.md`) |
| `docs/` | Architettura e decisioni (ADR) |

## Installare

Dall'ultima esecuzione della [CI](../../actions) (o dalla pagina dei rilasci, per le versioni `v…`) scarica:

- **Windows 11:** `Trillo-Setup-Windows`, poi avvia `Trillo-Setup.exe`. Non è firmato: se compare
  "PC protetto da Windows" scegli "Ulteriori informazioni" e poi "Esegui comunque".
- **CachyOS e altre distro:** `Trillo-Setup-Linux`, estrai `Trillo-Setup` e aprilo (o `./Trillo-Setup` dal terminale).

Non servono permessi di amministratore: Trillo si installa nella cartella dell'utente, con la voce nel menu,
l'icona sul desktop e l'avvio automatico (si possono togliere). Poi Trillo si aggiorna da solo: quando esce una
versione la scarica e mostra "Aggiorna a…" in alto; un clic, o il prossimo avvio, e riparte aggiornato.
Chiudendo la finestra Trillo resta attivo nell'icona vicino all'orologio e continua a ricevere messaggi, trilli
e chiamate; per chiuderlo del tutto: tasto destro sull'icona, "Esci da Trillo" (si cambia in Impostazioni >
Avvio e chiusura, dettagli in [ADR 021](docs/adr/021-resta-attivo.md)).
Per disinstallare: "App installate" su Windows, oppure il clic destro sulla voce di Trillo nel menu di KDE.
Dettagli in [ADR 009](docs/adr/009-installer.md).

## Provare la demo (senza server)

Scarica l'archivio per il tuo sistema dall'ultima esecuzione della [CI](../../actions), estrailo e avvia `trillo` (o `trillo.exe`).
La demo simula quattro colleghi e usa la tua webcam, se c'è.

Al primo avvio scegli "Prova la demo", oppure:

```sh
trillo --demo            # tema chiaro
trillo --demo --dark     # tema scuro
```

Senza webcam vedi le tue iniziali. Con `TRILLO_FAKE_CAMERA=1` l'app invia un'immagine generata al posto della webcam.

## Provare una chiamata vera

Servono [LiveKit](https://docs.livekit.io/home/self-hosting/local/) e `trillo-server` su un PC raggiungibile da tutti.

```sh
# 1. LiveKit in modalità sviluppo (chiave "devkey", segreto "secret")
livekit-server --dev --bind 0.0.0.0

# 2. Server di Trillo
TRILLO_TEAM_SECRET=un-codice-del-team \
LIVEKIT_URL=ws://IP-DEL-PC:7880 \
LIVEKIT_API_KEY=devkey LIVEKIT_API_SECRET=secret \
trillo-server

# 3. Su ogni PC del team: avvia trillo e, al primo avvio, scrivi
#    http://IP-DEL-PC:8080 come server e il codice del team. Oppure, senza salvare nulla:
trillo --server http://IP-DEL-PC:8080 --secret un-codice-del-team --room prova --name "Mario Rossi" --key "frase segreta"
```

Su Windows (PowerShell) le variabili si impostano con `$env:TRILLO_TEAM_SECRET="..."`.

La frase segreta (`--key`) serve solo a questa prova da riga di comando. Dall'app le chiamate partono dalle chat e la chiave arriva dal gruppo MLS:
il server e LiveKit non la vedono mai.

## Server per il team

Il server del team gira su Cloudflare Workers e le chiamate su LiveKit Cloud, entrambi gratis: vedi [`deploy/cloudflare.md`](deploy/cloudflare.md).
Chi preferisce una VM propria con LiveKit installato trova il kit in [`deploy/README.md`](deploy/README.md).

## Sviluppo

```sh
cargo test --workspace --no-default-features --features trillo-desktop/camera
cargo run -p trillo-desktop --no-default-features --features camera   # demo, senza LiveKit
```

Per provare gli adesivi senza una chiave di Google e senza spendere:

```sh
python3 tools/finto-nano-banana.py &
TRILLO_GEMINI_URL=http://127.0.0.1:8791/v1beta cargo run -p trillo-desktop --no-default-features --features camera
```

La build completa (con LiveKit) scarica libwebrtc già compilata e su Linux richiede **clang 21**.
La CI in `.github/workflows/ci.yml` mostra i pacchetti necessari.

### La web app per telefono

Servono Node 22 e `rustup target add wasm32-unknown-unknown`. Il motore è lo stesso del computer, compilato
per il browser: vedi [ADR 013](docs/adr/013-telefono.md). Come un telefono entra nell'account di chi ha già
Trillo sul computer: [ADR 014](docs/adr/014-piu-dispositivi.md). Notifiche a telefono chiuso e icona sulla
Home: [ADR 015](docs/adr/015-notifiche.md). Android (installazione dal browser e APK):
[ADR 016](docs/adr/016-android.md). Sul computer si parte dal menu del profilo,
«Telefono e dispositivi». Senza un telefono si prova con
`cargo run -p trillo-core --example phone -- 'INDIRIZZO'`, dove l'indirizzo è quello che la finestra del codice
copia con «Copia il link».

```sh
cd web
npm ci
npm run build      # compila il motore (crates/trillo-web) e la web app in web/dist
npm test           # prove in Chromium: vedi web/tests/README.md
```

Il server la serve all'indirizzo principale (`[assets]` in `apps/trillo-worker/wrangler.toml`): `wrangler dev`
e la pubblicazione vogliono `web/dist` già compilata. `npm run dev` avvia invece la pagina da sola e inoltra
le richieste a un server locale sulla porta 8787.

Documentazione in italiano, codice e commenti in inglese.

## Pubblicare una versione

1. Aggiorna `version` in `Cargo.toml` e scrivi le novità in una riga in `NOVITA.txt`.
2. Porta il cambio su `main`. Quando la CI di `main` è tutta verde, crea da sola il tag (per esempio `v0.4.2`)
   e la release su GitHub con gli installer appena provati, e li carica sul server del team: le app installate
   si aggiornano entro qualche ora. Se un passo fallisce non si rilascia niente; il push successivo con la
   stessa versione ci riprova.

Resta possibile anche il rilascio a mano: un tag `v…` che corrisponde alla versione. Se la CI di `main` è già
verde sullo stesso commit, il tag non ricompila nulla e prende gli installer di quella build. Serve il segreto GitHub `TRILLO_UPDATE_SECRET` (una frase di almeno 20 caratteri, scelta una volta sola):
vedi [ADR 010](docs/adr/010-aggiornamenti.md).

## Licenze di terze parti

Font Inter, Space Grotesk e Noto Color Emoji: SIL Open Font License 1.1 (vedi `apps/trillo-desktop/ui/fonts/README.md`).
Nomi e parole chiave delle emoji in italiano: dati CLDR di Unicode tramite `emojibase-data` (MIT).
`vendor/openmls_sqlite_storage`: copia di OpenMLS (MIT), vedi il suo `NOTICE.md`.
