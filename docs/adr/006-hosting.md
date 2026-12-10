# ADR 006 · Hosting su Cloudflare + LiveKit Cloud

**Stato:** accettata (10 dicembre 2026). Sostituisce la versione con Oracle Cloud.

**Decisione.** Il server di Trillo è un Cloudflare Worker scritto in Rust (`apps/trillo-worker`).
Oggi rilascia i token di chiamata; nella fase 3 ospiterà la casella dei messaggi cifrati MLS
su Durable Objects e i file cifrati su R2. Le chiamate passano da LiveKit Cloud (piano Build gratuito),
con la nostra interfaccia e cifratura end-to-end lato client.

**Perché.** La VM Ampere di Oracle Always Free non era disponibile a Milano ("Out of capacity")
e l'upgrade richiedeva una preautorizzazione sulla carta. I VPS economici in UE costano
da circa 10 €/mese (Hetzner CX/CAX non ordinabili da mesi). Così non c'è nessuna macchina
da aggiornare o tenere accesa.

**Alternative.** VM propria con il kit in `deploy/` (LiveKit, `trillo-server`, Caddy): resta valido
per chi vuole tutto in casa. Cloudflare Realtime per le chiamate (1.000 GB/mese gratis) se i limiti
di LiveKit Cloud non bastano, ma richiede di riscrivere la parte WebRTC del client.

**Conseguenze.** La logica dei token sta in `crates/trillo-tokens`, senza I/O né orologio, così
la usano sia `trillo-server` (sviluppo locale) sia il Worker. Il piano gratuito di LiveKit è un
tetto rigido: circa 16 ore al mese di chiamate audio a 5, da 4 a 12 ore di video in griglia.
Superato il tetto le chiamate falliscono fino al mese dopo, senza addebiti.
Gli account Cloudflare e LiveKit vanno creati da chi gestisce il team (`deploy/cloudflare.md`).
