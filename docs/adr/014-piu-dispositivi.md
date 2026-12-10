# ADR 014 — Più dispositivi per lo stesso account

**Stato:** accettato (fase 7, tappa 1). Il motore e il server ci sono e sono provati; la finestra "Collega il
telefono" del computer e il passaggio della cronologia arrivano con la tappa 4.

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
3. **La persona conferma sul computer** confrontando sei cifre, uguali sui due schermi, ricavate dal segreto del
   collegamento e dall'impronta. Servono a distinguere il proprio telefono da quello di chi avesse fotografato
   lo schermo. Il motore rifiuta di dire sì a chi non ha una prova valida, qualunque cosa chieda l'interfaccia.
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
7. **Niente passato dal server.** Il nuovo dispositivo riceve gli eventi delle conversazioni solo da quando è
   stato creato: quelli di prima non potrebbe decifrarli. La cronologia gliela passerà il computer, cifrata con
   una chiave ricavata dal segreto del collegamento (tappa 4).
8. **Un messaggio scritto dal telefono è "mio" anche sul computer**, e viceversa: niente notifica, niente
   trillo; ciò che leggo su uno risulta letto sull'altro. La conversazione non annuncia telefoni: "X ha aggiunto
   Y" compare solo quando entra o esce una persona.

**Conseguenze e limiti.**

- Il server non può collegare un dispositivo suo: non conosce il segreto del collegamento e senza prova il
  computer non conferma. Può però, come già per chi si registra, sostituire i key package di un dispositivo
  appena creato: la verifica delle chiavi tra persone resta fuori da questa fase.
- Se il telefono ricarica la pagina tra la lettura del QR e il sì, perde il proprio segreto: si ricomincia da
  un QR nuovo.
- I client 0.2.0 per computer continuano a funzionare (nessun tipo di evento nuovo), ma non sanno aggiungere
  un telefono alle conversazioni: per collegarne uno serve la 0.3.0. Un collega rimasto alla 0.2.0 vede una
  riga in più nella conversazione ("Elisa ha aggiunto Elisa") quando entra il telefono di un altro.
- Scollegare toglie l'accesso da quel momento: ciò che il telefono aveva già ricevuto resta sul telefono.
- Provato dal vero: due client nativi e, in Chromium, il motore del browser che si collega a un client nativo
  (`crates/trillo-core/tests/server.rs`, `web/tests/link.spec.ts`). Non ancora provato su un telefono vero.
