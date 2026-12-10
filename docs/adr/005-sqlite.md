# ADR 005 · Dati in SQLite

**Stato:** aggiornata il 10 dicembre 2026.

**Decisione.** SQLite ovunque.
- Server: lo SQLite integrato nel Durable Object `Team` (utenti, dispositivi, key package MLS,
  conversazioni, coda degli eventi, file cifrati divisi in pezzi da 1 MB).
- Client (`trillo-core`, con rusqlite): `trillo.db` con account, colleghi, chat e messaggi già
  decifrati; `mls.db` con lo stato MLS (chiavi e gruppi, tramite `openmls_sqlite_storage`).
  Entrambi stanno nella cartella privata dell'utente.

**File condivisi.** Per ora restano nel Durable Object (massimo 50 MB a file, 5 GB in tutto nel piano
gratuito) perché R2 richiede di attivare un abbonamento anche per la fascia gratuita. Il codice dei file
sta in funzioni separate (`store_blob`, `load_blob`), così passare a R2 tocca solo quelle.

**Alternative.** PostgreSQL: utile con molti utenti, oggi solo un servizio in più.
D1 (SQLite gestito di Cloudflare): non serve, il Durable Object ha già il suo SQLite ed è più veloce.

**Conseguenze.** MLS non può decifrare due volte lo stesso messaggio: l'archivio locale del client
è l'unica copia leggibile, va protetto come un segreto (e in futuro cifrato con una chiave del sistema).
