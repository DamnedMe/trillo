# ADR 006 · Hosting su Oracle Cloud + Cloudflare

**Stato:** accettata (dicembre 2026)

**Decisione.** Una VM Ampere (ARM) di Oracle Cloud Always Free in una regione UE ospita `trillo-server` e LiveKit.
Cloudflare fornisce il TURN gratuito per chi è dietro reti restrittive.

**Alternative.** Un PC sempre acceso in ufficio con Cloudflare Tunnel (piano B). Un VPS a pagamento (circa 5 €/mese).

**Conseguenze.** Le build del server vanno fatte anche per `aarch64`. L'account Oracle va creato da chi gestisce il team.
