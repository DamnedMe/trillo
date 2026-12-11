# ADR 015 — Notifiche sul telefono e icona sulla Home

**Stato:** accettato (fase 7, tappa 7). Server, web app e prove automatiche ci sono. Provato con un servizio di
notifiche finto e con un Chromium che si finge iPhone; **non ancora su un telefono vero** (vedi "Limiti").

**Contesto.** La web app del telefono riceve i messaggi solo mentre è aperta: chiusa, o con lo schermo spento,
il telefono non si accorge di niente, nemmeno di una chiamata. Serve il modo che i browser danno per raggiungere
un'app chiusa: le notifiche web (Web Push). Ma il server di Trillo non può leggere i messaggi, e una notifica
passa per il servizio del produttore del browser (Apple, Google, Mozilla). Su iPhone, poi, le notifiche arrivano
solo a un'app aggiunta alla schermata Home.

**Decisione.**

1. **Web Push secondo gli standard, senza altri servizi in mezzo.** Il telefono chiede al proprio browser un
   indirizzo a cui ricevere notifiche (`PushManager.subscribe`) e lo lascia sul server (`PUT /api/v1/push`). Il
   server manda le notifiche a quell'indirizzo (RFC 8030). Niente SDK di Firebase, niente account da creare: il
   server parla solo con i servizi dei browser, da un elenco chiuso (`trillo_push::audience`: Google, Apple,
   Mozilla, Microsoft). L'indirizzo arriva dal telefono, e senza elenco un client manomesso potrebbe far
   chiamare al server un indirizzo qualsiasi.
2. **La notifica dice chi e dove, mai cosa.** Il server non legge i messaggi, quindi scrive ciò che sa: il nome
   di chi scrive, e "Nuovo messaggio", "Ti ha mandato un trillo", "Ti sta chiamando" (per i gruppi "in un
   gruppo": il nome di un gruppo il server non lo conosce). Il testo lo si legge aprendo Trillo.
3. **Chi scrive dichiara solo se il messaggio fa rumore.** Il server non distingue un messaggio da una reazione
   o da un "letto". Chi manda aggiunge quindi in chiaro un'indicazione (`SendMessage.notify`): messaggio,
   trillo, chiamata, videochiamata; niente, per ciò che non deve suonare. È l'unica cosa in più che il server
   viene a sapere (delle chiamate sapeva già: i biglietti li emette lui).
4. **Cifrata per quel solo browser** (RFC 8291, `trillo_push::seal`): il servizio di Apple o di Google
   trasporta la notifica senza poterla leggere, nome compreso. Vede solo che il server di Trillo manda qualcosa
   a quel telefono, e un'etichetta (`Topic`) che è un'impronta e non dice niente.
5. **Scritta nel formato che i browser mostrano da soli** ("declarative web push" della Push API del W3C,
   `"web_push": 8030`): un iPhone recente la mostra anche se il codice dell'app non può girare; dove il formato
   non è conosciuto, il service worker dell'app (`web/public/sw.js`) legge gli stessi campi. Toccandola si apre
   `/?chat=…`, cioè Trillo su quella conversazione.
6. **A chi arriva.** Ai telefoni degli altri membri della conversazione (mai agli altri dispositivi di chi
   scrive), esclusi: chi ha lo stato "Non disturbare"; per i messaggi, chi ha silenziato quella chat (chiamate e
   trilli passano, come sul computer); chi ha Trillo collegato in quel momento, perché lì il messaggio arriva
   sulla connessione. Per sapere chi è collegato davvero, la web app chiude la connessione quando esce dallo
   schermo (non durante una chiamata), e il server considera andata una connessione che tace da 75 secondi: un
   telefono in tasca ferma la pagina senza chiuderla. In chiamata, con Trillo non sullo schermo, la notifica la
   mostra la pagina stessa, e lì può esserci il testo, che non lascia il telefono.
7. **L'elenco delle chat silenziate sta anche sul server**, per dispositivo: un iPhone toglie il permesso a
   un'app che riceve una notifica e non la mostra, quindi il filtro non può stare sul telefono.
8. **La chiave del server verso i servizi di notifica** (VAPID, RFC 8292) la genera il server al primo uso e
   resta nel suo archivio: nessun segreto in più da configurare. Il lasciapassare firmato vale 12 ore e viene
   riusato per 6: Apple chiede di non rifarlo a ogni messaggio.
9. **Quanto aspetta una notifica** un telefono spento: un giorno per un messaggio, un'ora per un trillo, un
   minuto per una chiamata (una chiamata di dieci minuti fa non deve "squillare"). Una nuova dello stesso tipo
   per la stessa chat prende il posto di quella non ancora consegnata.
10. **Un indirizzo che il servizio dà per scaduto** (404, 410) viene dimenticato. Un browser vale per un solo
    dispositivo: se si registra di nuovo, l'iscrizione di prima cade.
11. **Il service worker non tiene una copia dell'app.** Mostra le notifiche e apre la chat: Trillo si carica
    sempre dal server, come prima, e non resta mai una versione vecchia sul telefono.
12. **Si chiede il permesso quando ha senso:** alla fine del collegamento ("Tutto pronto"), poi con un widget in
    cima alla home finché la persona non risponde ("Più tardi" lo toglie), e sempre da "Tu e impostazioni".
13. **Icona sulla Home.** La web app ha un manifest (`web/public/manifest.webmanifest`) e le icone
    (`web/public/icone`, disegnate da `web/scripts/icons.mjs`): aggiunta alla Home si apre a tutto schermo.
    Sull'icona compare il numero delle chat da leggere, dove il telefono lo permette.
14. **Su iPhone prima la Home, poi il collegamento.** Un iPhone tiene ciò che l'icona salva (chat, chiavi)
    separato da Safari, e dà le notifiche solo all'icona. Collegare il telefono nella scheda di Safari che il QR
    apre lascerebbe l'icona vuota. Perciò su iPhone la pagina del QR non collega: spiega come aggiungere Trillo
    alla Home, e fa partire l'icona dall'indirizzo stesso del QR (un manifest scritto dalla pagina, con il
    codice dopo `#`: `web/src/home.ts`), così il collegamento riparte da lì. Se l'icona non porta il codice con
    sé, o è scaduto, lo si copia in Safari e lo si incolla nell'app. Un codice provato una volta non viene
    riprovato a ogni avvio. Chi preferisce può restare in Safari, senza notifiche.
15. **Su Android Trillo si installa dal browser** (tappa 8). Chrome e i browser suoi parenti dicono alla
    pagina quando può essere installata; la pagina lo propone da sé (`web/src/install.ts`): un widget in cima
    alla home, una volta sistemate le notifiche, e una voce in "Tu e impostazioni". Il telefono costruisce
    un'app vera attorno alla pagina, con icona e notifiche, e la tiene aggiornata: niente file da scaricare,
    niente chiave di firma. Un no al widget viene ricordato; la voce nelle impostazioni resta. Per chi
    preferisce un file da installare c'è anche un APK: [ADR 016](016-android.md).

**Limiti noti.**

- **Mai provato su un telefono vero.** Le prove coprono: cifratura (con l'esempio dell'RFC 8291), firma del
  lasciapassare, ciò che un servizio di notifiche riceve dal server e ciò che il browser ne ricava, le regole su
  chi viene avvisato, il service worker in Chromium, le schermate. Non coprono: i servizi veri di Apple e
  Google, la notifica con Trillo chiuso, che cosa fa un iPhone dell'indirizzo dell'icona.
- **Su iPhone solo dall'icona sulla Home** (iOS 16.4 o più recente), ed è la persona a doverla aggiungere.
- **Una chiamata arriva come notifica**, non con lo squillo a tutto schermo di un telefono: una web app non può.
  Vale un minuto.
- **Le notifiche per ciò che parte da un computer** arrivano solo da una versione del computer che dichiara se
  il messaggio fa rumore (punto 3): quelle fino alla 0.3.0 non lo fanno, quindi serve la versione dopo.
- **Nei gruppi non c'è il nome del gruppo** (il server non lo conosce).
- **Niente lettore di codici QR dentro l'app:** servirebbe una libreria in più. Su iPhone il codice si inquadra
  con la fotocamera, che apre Safari.
- Chi toglie il permesso dalle impostazioni del telefono lo può ridare solo da lì.

**Alternative scartate.**

- *Decifrare il messaggio nel service worker per mostrarne il testo.* Dovrebbe caricare il motore (quasi 4 MB) e
  aprire l'archivio, che la pagina tiene aperto in esclusiva, nei pochi secondi che un telefono concede.
- *Notifiche senza nome né tipo ("Hai una novità").* Più riservate verso il server di quanto serva: il server sa
  già chi scrive a chi.
- *Un servizio di notifiche di terzi.* Un altro soggetto che vede chi scrive a chi, e un account da mantenere.
- *La chiave VAPID come segreto di configurazione.* Un segreto in più da inserire a mano, senza vantaggi: se
  l'archivio del server si perde, si perdono comunque le iscrizioni.
