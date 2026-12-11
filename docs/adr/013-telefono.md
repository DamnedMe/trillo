# ADR 013 · Trillo sul telefono: lo stesso motore, dentro il browser

**Stato:** accettata (dicembre 2026). Descrive le tappe 2, 3 e 5 della fase 7; le tappe seguenti la completeranno.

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
   stretta: solo script e stili di questo server, WebAssembly compreso; nessun contenuto di terzi (i font,
   Inter e Space Grotesk, sono ospitati qui).
8. **Pagina "Verifica del telefono"** (`web/src/diagnosis.tsx`, all'indirizzo `/?verifica`): prova sul telefono
   stesso il motore vero (archivio, MLS, cifratura dei file, collegamento al server) su file di prova, ed elenca
   ciò che il browser offre per notifiche e chiamate. Non invia niente: il risultato si copia a mano.
9. **Prove automatiche** (`web/tests`, in CI nel job del Worker, con Chromium): la verifica passa e l'archivio
   resta dopo aver ricaricato; un browser si registra e scambia messaggi cifrati, nei due sensi, con un client
   da computer (`crates/trillo-core/examples/peer.rs`), ricevendo la risposta dalla connessione live; le stesse
   cose fatte dalle schermate, come le farebbe una persona.
10. **Le schermate** (tappa 3) sono quelle del Canvas "Trillo – Interfaccia mobile": primo avvio, elenco delle
    chat con i widget, conversazione, nuova chat o gruppo, "Tu e impostazioni".
    - `web/src/session.ts` tiene il quadro che le schermate mostrano (account, colleghi, chat, conversazione
      aperta) e lo rilegge dal motore ogni volta che il motore dice che qualcosa è cambiato. Le schermate
      (`web/src/screens`) non parlano mai col motore da sole.
    - Ogni schermata sopra l'elenco è un passo della cronologia del browser: il "indietro" del telefono (tasto o
      gesto dal bordo) fa ciò che fa la freccia sullo schermo.
    - Il tema (chiaro o scuro) è `data-tema` sulla radice. Lo sceglie `web/public/tema.js` prima del primo
      disegno: la scelta della persona, altrimenti la preferenza del telefono. È un file a parte perché la
      Content-Security-Policy non ammette script scritti nella pagina.
    - L'app è alta quanto la parte di pagina che si vede (`web/src/viewport.ts`): quando esce la tastiera, il
      campo del messaggio le resta appoggiato sopra e la barra col nome non scivola via.
    - I messaggi scorrono sotto due barre di vetro. Chromium sfoca solo ciò che sta dietro il vetro stesso e
      attenua la sfocatura verso i bordi: su una barra così bassa il testo sotto restava leggibile. La
      sfocatura la fa quindi uno strato più grande della barra, ritagliato alla sua forma (`web/src/style.css`).
    - Le chiamate non ci sono ancora (tappa 6): un messaggio "chiamata avviata" compare con la sua riga e
      l'invito a rispondere dal computer.
    - "Entra con il codice del team" crea una persona nuova del team su quel telefono: serve a provare la web
      app prima che il computer sappia mostrare il QR (tappa 4). La strada normale resta il QR.

11. **Il resto della chat** (tappa 5): file e foto, messaggi vocali, adesivi ricevuti, sondaggi, riunioni,
    risposte, reazioni, modifica, eliminazione, inoltro, e il calendario con la settimana.
    - **Byte tra pagina e motore.** Oltre a `call` (JSON) il motore ha `call_with` (un comando più dei byte:
      `send_file`, `send_voice`) e `bytes` (un comando che risponde con dei byte: `file`, `voice`). Tra pagina e
      worker i byte viaggiano come `ArrayBuffer` trasferiti, senza copie in base64.
    - **Un solo comando per i messaggi che la pagina sa comporre**: `send` accetta testo (anche in risposta o
      inoltrato), sondaggio, voto, reazione, modifica, eliminazione, e file, vocali e adesivi già caricati (per
      inoltrarli senza caricarli due volte). Gli altri tipi li rifiuta. Le riunioni passano da `plan_event`,
      `answer_event`, `cancel_event`, che fanno gli stessi controlli del computer.
    - **Vocali.** Il browser registra nel suo formato (`MediaRecorder`); alla fine la pagina decodifica e porta
      tutto a un canale, 16 kHz, 16 bit (`web/src/voice.ts`), e il motore lo impacchetta come fa il computer
      (`trillo_media::voice`, senza scheda audio: la crate è usata con le sole funzioni di codifica). Per
      l'ascolto il motore restituisce un WAV, che ogni browser suona. Un vocale viene scaricato quando compare
      sullo schermo, così il tocco su "ascolta" lo fa partire subito: un telefono può rifiutare l'audio che
      parte troppo dopo il tocco.
    - **File ricevuti.** I byte decifrati diventano indirizzi `blob:` della pagina (`web/src/media.ts`). Solo
      PNG, JPEG, GIF e WebP ricevono il loro tipo e si vedono nella chat; tutto il resto, SVG compreso, è
      `application/octet-stream` e si può solo scaricare: niente che un collega manda può aprirsi come pagina
      di Trillo. Le foto fino a 12 MB si mostrano da sole, le altre al tocco. La pagina tiene in memoria fino a
      150 MB di file, poi lascia andare i più vecchi.
    - **Fogli e "indietro".** Azioni su un messaggio, allegati, sondaggio, riunione e foto a tutto schermo
      salgono dal basso sopra la schermata; ognuno è un passo della cronologia del browser, così il "indietro"
      del telefono lo chiude. Le azioni su un messaggio si aprono tenendo premuto (o con Invio, da tastiera).
    - **Scelte fatte qui, da confermare con chi la usa:** il vocale si registra con un tocco e si manda con un
      altro (non tenendo premuto); nel campo del messaggio non c'è il tasto di emoji e adesivi (le emoji
      vengono dalla tastiera del telefono, gli adesivi si ricevono e si inoltrano); le reazioni rapide sono sei.
    - **Prova automatica** (`web/tests/rich.spec.ts`): due telefoni finti, ognuno col suo archivio, si
      scambiano tutto questo dalle schermate; il microfono è quello finto di Chromium.

**Conseguenze e limiti.**

- Il codice di una web app arriva dal server a ogni apertura: chi controllasse il server potrebbe servirne uno
  alterato. L'app per computer, con gli aggiornamenti firmati (ADR 010), non ha questo rischio. È il prezzo
  per avere Trillo su iPhone senza App Store, ed è stato detto al team.
- Il WebSocket di un browser non può portare intestazioni: il motore chiede al server un biglietto valido per
  una sola connessione entro un minuto (`POST /api/v1/socket/ticket`) e lo mette nell'indirizzo (`?ticket=`).
  Il token del dispositivo non viaggia mai in un indirizzo; `?token=` non è più accettato.
- Navigazione privata e browser vecchi non offrono lo spazio privato: la verifica lo dice.
- Provato finora solo in Chromium. Safari su iPhone va verificato su un telefono vero: la pagina di verifica
  serve a questo. Il WebKit di Playwright, senza un profilo su disco, si comporta come in navigazione privata
  (niente spazio privato): la prova in CI gliene dà uno, e resta un indizio, non una garanzia.
- Uscire da un telefono che è l'unico dispositivo dell'account non è previsto: il server non scollega l'ultimo
  dispositivo (ADR 014), e svuotare solo il browser lascerebbe nel team una persona che nessuno può più usare.
- Il collegamento come secondo dispositivo dello stesso utente è nell'ADR 014.
- Per sviluppare la web app servono Node 22 e il target `wasm32-unknown-unknown`: vedi `README.md`.
