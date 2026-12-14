# ADR 017 — I link: cliccabili, con l'anteprima sotto il messaggio

**Stato:** accettato (2026-12-14). Provato qui su PC (Xvfb, una pagina finta su una macchina locale) e fra due
telefoni (Playwright, `web/tests/links.spec.ts`, con la risposta del server finta). **Non provato** con siti veri
dal server pubblico né su un telefono vero.

**Contesto.** Un link in un messaggio era solo testo. Damian ha chiesto che venga riconosciuto e mostri
un'anteprima, su PC e telefono. Tra le quattro proposte grafiche (lavagne "Anteprima dei link") ha scelto la
**C**: una tessera di vetro agganciata sotto la bolla, con l'immagine e il titolo sopra, poi il sito e "Apri".

**Decisione.**

1. **Chi riconosce un link.** Le regole stanno in un posto solo, `trillo-protocol/src/links.rs`, usate dal PC,
   dal motore del telefono e dal server: `http(s)://…`, `www.…` e nomi nudi con un dominio noto
   (`esempio.it/pagina`). Mai indirizzi IP, `localhost` né `nome:password@host`. Il resto del messaggio resta
   testo; il link si sottolinea e si apre nel browser.
2. **L'anteprima la prepara chi invia e viaggia cifrata nel messaggio.** `Body::Text` ha un campo in più,
   `link: Option<LinkPreview>` (indirizzo, titolo, descrizione, sito, immagine). L'immagine è rifatta piccola
   (JPEG, al massimo 720 px) e caricata come gli allegati, cifrata. Chi riceve non apre nessun sito e il server
   non vede l'indirizzo. Le versioni vecchie ignorano il campo e mostrano il testo.
3. **Il PC legge la pagina da sé** (`apps/trillo-desktop/src/links.rs`), quando si smette di scrivere per 0,7 s:
   il sito vede l'indirizzo IP di chi invia, come in Signal.
4. **Il telefono la chiede al server di Trillo** (scelta di Damian, 2026-12-14): un browser non può leggere
   altri siti (CORS). `GET /api/v1/preview?url=…`, solo per chi è del team; il Worker legge la pagina (al
   massimo 1 MB, l'immagine al massimo 3 MB, niente SVG) e risponde. **Non salva niente e non scrive
   l'indirizzo nei log**, ma lo vede: è il prezzo di questa scelta, solo per i link mandati dal telefono.
5. **Sopra il campo di scrittura** compare l'anteprima del primo link, con la X per mandare solo il link.
   Un messaggio modificato perde l'anteprima se il link non c'è più.

**Limiti.** Le pagine che si costruiscono solo con JavaScript non hanno titolo da leggere: il link resta
cliccabile senza tessera. Sul server, un'immagine con indirizzo relativo dopo un redirect può mancare.
