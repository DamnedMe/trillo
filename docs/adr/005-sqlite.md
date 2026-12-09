# ADR 005 · Dati in SQLite

**Stato:** accettata (dicembre 2026)

**Decisione.** SQLite sia sul server (con sqlx) sia nel client (con rusqlite, per la cache locale e la ricerca).
Per 5 persone basta e avanza, e un solo file si salva e si sposta facilmente.

**Alternative.** PostgreSQL: utile con molti utenti o più server, oggi solo un servizio in più da gestire.

**Conseguenze.** Backup = copia del file (con `VACUUM INTO`). Se un giorno servirà Postgres, sqlx permette di migrare.
