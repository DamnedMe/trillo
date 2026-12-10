# Trillo

App desktop leggera per la messaggistica del team, con chiamate audio e video cifrate end-to-end.
Scritta in Rust, interfaccia in [Slint](https://slint.dev). Gira su Windows 11 e Linux (Wayland e PipeWire).

> Stato: **fase 2, prototipo della videochiamata.** Chat, calendario e installer arrivano nelle fasi successive.

## Struttura

| Cartella | Contenuto |
|---|---|
| `crates/trillo-protocol` | Tipi condivisi tra client e server (richieste, presenza) |
| `crates/trillo-crypto` | Derivazione delle chiavi (oggi: chiave della chiamata; poi MLS) |
| `crates/trillo-core` | Logica dell'app senza interfaccia (es. limite dei trilli) |
| `crates/trillo-media` | Webcam, condivisione schermo, collegamento a LiveKit, demo locale |
| `crates/trillo-tokens` | Controllo delle richieste e token di chiamata (usato da server e Worker) |
| `apps/trillo-desktop` | L'app (binario `trillo`) |
| `apps/trillo-server` | Server per lo sviluppo locale (binario `trillo-server`) |
| `apps/trillo-worker` | Il server del team su Cloudflare Workers |
| `docs/` | Architettura e decisioni (ADR) |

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

La frase segreta (`--key`) attiva la cifratura end-to-end dei flussi audio e video: tutti devono usare la stessa frase.
Il server e LiveKit non la vedono mai. Nella fase 3 la chiave arriverà dal gruppo MLS e l'opzione sparirà.

## Server per il team

Il server del team gira su Cloudflare Workers e le chiamate su LiveKit Cloud, entrambi gratis: vedi [`deploy/cloudflare.md`](deploy/cloudflare.md).
Chi preferisce una VM propria con LiveKit installato trova il kit in [`deploy/README.md`](deploy/README.md).

## Sviluppo

```sh
cargo test --workspace --no-default-features --features trillo-desktop/camera
cargo run -p trillo-desktop --no-default-features --features camera   # demo, senza LiveKit
```

La build completa (con LiveKit) scarica libwebrtc già compilata e su Linux richiede **clang 21**.
La CI in `.github/workflows/ci.yml` mostra i pacchetti necessari.

Documentazione in italiano, codice e commenti in inglese.

## Licenze di terze parti

Font Inter e Space Grotesk: SIL Open Font License (vedi `apps/trillo-desktop/ui/fonts/README.md`).
