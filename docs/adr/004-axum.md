# ADR 004 · Server con axum

**Stato:** accettata (dicembre 2026)

**Decisione.** `trillo-server` è scritto in Rust con axum e tokio, così il team usa un solo linguaggio
e i tipi in `trillo-protocol` sono condivisi tra client e server.
I client parlano con il server via HTTPS (richieste) e WebSocket (eventi in tempo reale).

**Alternative.** Matrix (Synapse/Conduit): completo ma pesante e con un modello diverso dal nostro.
Un backend gestito (Firebase, Supabase): dipendenza esterna e dati fuori dal nostro controllo.
