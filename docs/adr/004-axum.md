# ADR 004 · Server: Worker Cloudflare in Rust (prima: axum)

**Stato:** aggiornata il 10 dicembre 2026. La prima versione sceglieva axum su una VM propria.

**Decisione.** Il server di produzione è `apps/trillo-worker`: un Cloudflare Worker scritto in Rust
con workers-rs. Tutto lo stato del team vive in un solo Durable Object (`Team`), che serializza
le richieste: un solo punto decide l'ordine dei messaggi e l'epoch MLS di ogni conversazione.
I client parlano via HTTPS (`/api/v1/...`) e ricevono una notifica sul WebSocket quando c'è qualcosa
di nuovo; gli eventi veri li leggono sempre dalla coda (`/api/v1/events?after=`), così una
connessione caduta non perde nulla.

`apps/trillo-server` (axum) resta per lo sviluppo locale delle chiamate e per chi vuole una VM
propria con il kit in `deploy/`. I tipi della API stanno in `trillo-protocol`, condivisi da tutti.

**Perché.** Niente macchine da tenere accese o aggiornare (vedi ADR 006). Un Durable Object con
WebSocket in ibernazione costa zero quando nessuno scrive, e per 5 persone il piano gratuito basta.

**Alternative.** axum su VM (la scelta iniziale). Matrix (Synapse/Conduit): completo ma pesante.
Firebase o Supabase: dati e logica fuori dal nostro codice Rust.

**Conseguenze.** Il codice del Worker compila solo per `wasm32`; la logica senza I/O sta in crate
normali (`trillo-tokens`, `trillo-protocol`) con i loro test. La CI avvia il Worker in locale con
`wrangler dev` e fa chattare tre client di prova prima di pubblicarlo.
