# ADR 013 · Trillo sul telefono: lo stesso motore, dentro il browser

**Stato:** accettata (dicembre 2026). Descrive la tappa 2 della fase 7; le tappe seguenti la completeranno.

**Contesto.** Il team vuole Trillo anche sul telefono, iPhone e Android. Su iPhone non esiste un file da
installare come l'APK: fuori dall'App Store resta solo la web app. Si è deciso quindi di fare una **web app**
(per iPhone, e base di tutto) e un **APK per Android** che la contiene, entrambi raggiunti da un QR mostrato
dall'app per computer, che collega il telefono all'account e gli passa la cronologia. L'interfaccia è in
**TypeScript**; cifratura, archivio e protocollo restano quelli del computer.

**Decisione.**

1. **Un solo motore.** `trillo-protocol`, `trillo-crypto` e `trillo-core` si compilano anche per
   `wasm32-unknown-unknown`. Niente viene riscritto in JavaScript: MLS, archivio e regole sono lo stesso codice
   che gira sul computer, e una prova automatica fa parlare le due versioni tra loro. Le differenze stanno in
   pochi punti segnati con `cfg(target_arch = "wasm32")`:
   - `trillo-core/src/http.rs`: `ureq` sul computer, `XMLHttpRequest` sincrona nel browser;
   - `trillo-core/src/time.rs`: gli orologi (`std` nel browser va in errore), da usare al posto di `std::time`;
   - `live.rs` (WebSocket su un thread) resta solo sul computer: nel browser la connessione la tiene il Worker;
   - nessun WAL e nessun controllo "il file esiste" sull'archivio.
2. **Il motore vive in un Worker dedicato** (`crates/trillo-web`, `web/src/engine/worker.ts`). Sul computer il
   motore blocca il proprio thread mentre parla con server e disco; nel browser blocca il proprio Worker, e la
   pagina resta libera. Per questo la richiesta HTTP sincrona, che i browser vietano alle pagine ma ammettono
   nei Worker, è la scelta giusta e non un ripiego: evita di rendere asincrono tutto `trillo-core`.
3. **Archivio: SQLite nello spazio privato del browser (OPFS).** `rusqlite` 0.41 compila SQLite per il browser
   (`sqlite-wasm-rs`); i file passano da `sqlite-wasm-vfs` con il pool di "sync access handle", che non richiede
   `SharedArrayBuffer` né intestazioni speciali. Vincoli accettati: una sola connessione per archivio (per
   questo `Mls::open` ne usa una sola), niente WAL, e **una sola scheda alla volta**: il Worker prende un
   blocco (Web Locks) e una seconda scheda riceve "Trillo è già aperto in un'altra scheda".
4. **`openmls_sqlite_storage` tenuto nel repository** (`vendor/`, vedi il suo `NOTICE.md`). La versione 0.3.0
   fissa `rusqlite` 0.37, che nel browser non compila, e in un progetto non possono convivere due SQLite. La
   copia è il sorgente 0.3.0 invariato, con le sole dipendenze aggiornate. Un archivio creato dalla 0.2.0 si
   apre senza conversioni. Va tolta quando esce una versione stabile che usa `rusqlite` ≥ 0.38.
5. **La pagina parla al motore con comandi JSON** (`engine.rs`, `web/src/engine/protocol.ts`), come la finestra
   del computer parla al suo thread. Oltre a quelli passano il confine solo `start` e `selftest`. I tipi che la
   pagina riceve (`view.rs`) sono separati da quelli interni: il token del dispositivo e le chiavi MLS non
   escono dal Worker.
6. **Interfaccia: Preact e Vite**, senza altre librerie. Il motore pesa 3,6 MB (1,4 MB compressi); tutto il
   resto, oggi, meno di 50 kB.
7. **La web app la serve il server di Trillo** (file statici del Worker, `[assets]` in `wrangler.toml`): pagina
   e API hanno la stessa origine, quindi niente CORS. `web/public/_headers` impone una Content-Security-Policy
   stretta: solo script e stili di questo server, WebAssembly compreso; nessun contenuto di terzi (i font
   saranno ospitati qui).
8. **Pagina "Verifica del telefono"** (`web/src/diagnosis.tsx`), per ora la pagina iniziale: prova sul telefono
   stesso il motore vero (archivio, MLS, cifratura dei file, collegamento al server) su file di prova, ed elenca
   ciò che il browser offre per notifiche e chiamate. Non invia niente: il risultato si copia a mano.
9. **Prove automatiche** (`web/tests`, in CI nel job del Worker, con Chromium): la verifica passa e l'archivio
   resta dopo aver ricaricato; un browser si registra e scambia messaggi cifrati, nei due sensi, con un client
   da computer (`crates/trillo-core/examples/peer.rs`), ricevendo la risposta dalla connessione live.

**Conseguenze e limiti.**

- Il codice di una web app arriva dal server a ogni apertura: chi controllasse il server potrebbe servirne uno
  alterato. L'app per computer, con gli aggiornamenti firmati (ADR 010), non ha questo rischio. È il prezzo
  per avere Trillo su iPhone senza App Store, ed è stato detto al team.
- Il WebSocket di un browser non può portare intestazioni: il token del dispositivo viaggia nell'indirizzo
  (`?token=`), che il server già accettava. Resta nel Worker e non viene scritto nei log della pagina; nella
  tappa 1 verrà sostituito da un biglietto a breve scadenza.
- Navigazione privata e browser vecchi non offrono lo spazio privato: la verifica lo dice.
- Provato finora solo in Chromium. Safari su iPhone va verificato su un telefono vero: la pagina di verifica
  serve a questo.
- Non c'è ancora il collegamento come secondo dispositivo dello stesso utente (tappa 1): nelle prove il browser
  si registra come un collega nuovo.
- Per sviluppare la web app servono Node 22 e il target `wasm32-unknown-unknown`: vedi `README.md`.
