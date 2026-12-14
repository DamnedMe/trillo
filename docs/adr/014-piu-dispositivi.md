# ADR 014 — Più dispositivi per lo stesso account

**Stato:** accettato (fase 7, tappe 1 e 4). Motore, server, finestra "Telefono e dispositivi" del computer
(dalla 0.3.0) e passaggio della cronologia ci sono e sono provati.

**Contesto.** Finora un account aveva un solo dispositivo: chi si registrava con il codice del team era una
persona nuova. Il telefono deve invece entrare nell'account che la persona ha già sul computer, senza password
(Trillo non ne ha) e senza che il server possa attaccare a un account un dispositivo suo.

**Decisione.**

1. **Si collega dal computer, con un QR.** Il computer apre una richiesta sul server (`POST /api/v1/links`,
   dura 5 minuti, una per persona) e genera da sé 32 byte casuali, il *segreto del collegamento*. Il QR porta
   `https://server/#collega=<richiesta>.<segreto>`: la parte dopo `#` resta nel browser del telefono, il server
   non la riceve mai.
2. **Il telefono prova di aver letto il QR.** Genera un proprio segreto, ne manda al server l'impronta
   (SHA-256) con il nome del dispositivo e una prova: HMAC-SHA-256, con il segreto del collegamento, di
   richiesta, impronta e nome (`trillo_crypto::link`). Solo il computer può controllarla. Una richiesta accetta
   un solo dispositivo.
3. **Il computer lo fa entrare da solo** (scelta di Damian, 14 dicembre 2026; prima la persona confrontava sei
   cifre e cliccava «Sì, collega»). Basta una prova valida: chi ha letto il QR da questo schermo entro i cinque
   minuti entra, con le chat. Il motore rifiuta sempre chi non ha una prova valida. Subito dopo la finestra mostra
   «Telefono collegato» con «Scollega», per chi non è stato lui. Le sei cifre restano sul telefono, piccole, per
   i computer non ancora aggiornati, che chiedono ancora la conferma.
   *Prezzo:* chi fotografasse il QR mentre è sullo schermo, e lo usasse prima del telefono vero, riceverebbe la
   cronologia. Il QR avverte di non mostrarlo ad altri.
4. **Il server crea il dispositivo solo alla fine**, quando il telefono si ripresenta con il proprio segreto dopo
   il sì: gli dà identificativo e token, e cancella la richiesta. Non conserva mai un token in chiaro.
5. **Sono i dispositivi di una persona ad aggiungere i suoi nuovi dispositivi alle conversazioni.** Quando il
   telefono carica i suoi key package il server lo annuncia; il computer della stessa persona lo vede e, in ogni
   conversazione, fa un commit MLS che aggiunge quel dispositivo (`Client::sync_devices`). Chi crea una
   conversazione o aggiunge un collega prende i key package di tutti i suoi dispositivi, e dei propri.
   Per il server un membro resta una persona; per MLS è un dispositivo, come è sempre stato nel codice.
6. **Scollegare** (`DELETE /api/v1/devices/{id}`, mai l'ultimo): il server dimentica il dispositivo, ne chiude
   le connessioni e lo annuncia; un altro dispositivo della stessa persona lo toglie da ogni conversazione con un
   commit, così le chiavi cambiano e quello scollegato non legge più niente. Un account ha al massimo 8
   dispositivi.
7. **Niente passato dal server: la cronologia la passa il computer.** Il nuovo dispositivo riceve gli eventi
   delle conversazioni solo da quando è stato creato: quelli di prima non potrebbe decifrarli. Dopo il sì il
   computer lo fa entrare in ogni conversazione, poi copia il proprio archivio (conversazioni, messaggi,
   reazioni, voti, letture, calendario; i file restano sul server, nei messaggi ci sono le loro chiavi), lo
   cifra con una chiave ricavata dal segreto del collegamento (HKDF, XChaCha20-Poly1305) e lo lascia sul server
   per quel solo dispositivo (`PUT /api/v1/devices/{id}/history`; il telefono lo prende con
   `GET /api/v1/history` e lo fa cancellare; se nessuno lo prende sparisce dopo un giorno). La copia dice fino
   a quale evento arriva: il telefono la prende **prima** di leggere gli eventi e poi applica solo quelli
   successivi, perché una reazione è un interruttore e applicata due volte si spegnerebbe
   (`trillo_core::history`, `Client::hand_history`, `take_history`). Se la copia non arriva, dopo venti
   secondi il telefono offre di proseguire senza: vedrà le conversazioni da quel momento in poi.
8. **Un messaggio scritto dal telefono è "mio" anche sul computer**, e viceversa: niente notifica, niente
   trillo; ciò che leggo su uno risulta letto sull'altro. La conversazione non annuncia telefoni: "X ha aggiunto
   Y" compare solo quando entra o esce una persona.

**Conseguenze e limiti.**

- Il server non può collegare un dispositivo suo: non conosce il segreto del collegamento e senza prova il
  computer non conferma. Può però, come già per chi si registra, sostituire i key package di un dispositivo
  appena creato: la verifica delle chiavi tra persone resta fuori da questa fase.
- Se il telefono ricarica la pagina tra la lettura del QR e il sì, perde il proprio segreto: si ricomincia da
  un QR nuovo. Dopo il sì può ricaricare: la chiave della cronologia resta nel suo archivio finché non l'ha
  presa o ci ha rinunciato.
- Il server vede quanto pesa la cronologia cifrata, non che cosa contiene. Una cronologia oltre i 50 MB viene
  accorciata agli ultimi messaggi di ogni conversazione (5000, poi 1000, poi 200).
- Chi non può inquadrare il QR può copiare lo stesso indirizzo dal computer e aprirlo sul telefono: vale una
  volta, per cinque minuti, e serve comunque la conferma delle sei cifre.
- **Su iPhone il collegamento parte dall'icona sulla Home, non da Safari** (dalla tappa 7): un iPhone tiene
  separato ciò che salvano Safari e l'icona, e dà le notifiche solo all'icona. La pagina che il QR apre in
  Safari spiega come aggiungere Trillo alla Home e passa il codice all'icona; al tocco su «Fatto, l'ho
  aggiunta» lo copia anche negli appunti, e se l'icona non lo ha ricevuto basta un tocco su «Incolla e collega».
  Dopo il collegamento la pagina chiede al browser di non cancellare la sua memoria (`navigator.storage.persist`). I cinque minuti del codice valgono anche qui. Vedi [ADR 015](015-notifiche.md), punto 14.
- I client 0.2.0 per computer continuano a funzionare (nessun tipo di evento nuovo), ma non sanno aggiungere
  un telefono alle conversazioni: per collegarne uno serve la 0.3.0. Un collega rimasto alla 0.2.0 vede una
  riga in più nella conversazione ("Elisa ha aggiunto Elisa") quando entra il telefono di un altro.
- Scollegare toglie l'accesso da quel momento: ciò che il telefono aveva già ricevuto resta sul telefono.
- Provato dal vero: due client nativi e, in Chromium, il motore del browser che si collega a un client nativo
  e ne riceve la cronologia (`crates/trillo-core/tests/server.rs`, `web/tests/link.spec.ts`,
  `web/tests/app.spec.ts`); la finestra del computer, a mano, con `cargo run -p trillo-core --example phone`
  che fa da telefono. Non ancora provato su un telefono vero.
