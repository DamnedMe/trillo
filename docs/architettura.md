# Architettura

Il documento completo, con il diagramma, è su Claude Docs:
**Trillo · Architettura (v0.1)**: https://claude.ai/artifact/U5Tx3QKjQCAEJwe64qUnk9

In breve:

- **Client** in Rust + Slint. Una sola base di codice per Windows 11 e Linux.
- **Server del team** (`trillo-server`, axum + SQLite) per account, messaggi cifrati, file e calendario.
  Nel prototipo emette solo i token per le chiamate.
- **Chiamate** con LiveKit (SFU) e TURN di Cloudflare. I flussi sono cifrati end-to-end con una chiave
  che il server non conosce.
- **Chat** cifrata end-to-end con MLS (OpenMLS). Il server vede solo dati cifrati.
- **Hosting**: server su Cloudflare Workers, chiamate su LiveKit Cloud (ADR 006).

Le decisioni principali sono in [`adr/`](adr/).
