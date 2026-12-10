# Architettura

Il documento completo, con il diagramma, è su Claude Docs:
**Trillo · Architettura (v0.1)**: https://claude.ai/artifact/U5Tx3QKjQCAEJwe64qUnk9

In breve:

- **Client** in Rust + Slint. Una sola base di codice per Windows 11 e Linux.
- **Server del team** su Cloudflare Workers (`trillo-worker`): account, rubrica, key package MLS, coda dei
  messaggi cifrati, file cifrati e token delle chiamate. `trillo-server` (axum) resta per lo sviluppo locale.
- **Chiamate** con LiveKit (SFU). I flussi sono cifrati end-to-end con una chiave ricavata dal gruppo MLS
  della chat, che il server non conosce.
- **Chat** cifrata end-to-end con MLS (OpenMLS). Il server vede solo dati cifrati.
- **Calendario**: le riunioni sono messaggi cifrati nella chat degli invitati (ADR 008).
- **Hosting**: server su Cloudflare Workers, chiamate su LiveKit Cloud (ADR 006).
- **Installer** Slint per utente, senza amministratore, uguale su Windows e Linux (`trillo-installer`, ADR 009).
- **Aggiornamenti automatici** firmati dalla CI e distribuiti dal server del team (`trillo-update`, ADR 010).
- **Emoji** a colori con un font incluso nell'app, selettore con ricerca in italiano e reazioni (ADR 011).

Le decisioni principali sono in [`adr/`](adr/).
