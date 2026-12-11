# ADR 002 · Chiamate con LiveKit (SFU)

**Stato:** accettata (dicembre 2026)

**Contesto.** Servono chiamate audio e video fino a 5 persone, con condivisione schermo e cifratura end-to-end.

**Decisione.** LiveKit come server SFU (self-hosted) e il suo SDK Rust nel client. Ogni partecipante invia un
solo flusso e il server lo inoltra agli altri. La cifratura end-to-end dei frame (AES-GCM) è attiva:
la chiave è derivata nel client e il server non la conosce.

**Alternative.** Mesh WebRTC senza server: con 5 persone ognuno invia 4 flussi, troppo pesante.
Jitsi o mediasoup: nessun SDK Rust maturo.

**Conseguenze.** Il crate `webrtc-sys` scarica libwebrtc già compilata e su Linux richiede clang 21 per la build.
Serve una porta UDP aperta sul server e un TURN (Cloudflare) per le reti più chiuse.

**Dal telefono (dicembre 2026).** La web app entra nelle stesse stanze con `livekit-client`, la libreria di LiveKit
per browser, e con la stessa chiave dei frame: vedi il punto 12 dell'ADR 013.
