# ADR 016 — Trillo su Android: installato dal browser, oppure con un APK

**Stato:** accettato (fase 7, tappa 8). Il tasto "Installa Trillo", la firma, il server e la CI ci sono e sono
provati qui; **l'APK non è mai stato compilato fuori dalla CI né installato su un telefono** (vedi "Limiti").

**Contesto.** Il team voleva per Android un file da installare, raggiunto dal QR del computer. Nel frattempo la
web app ha tutto ciò che serve a un browser per installarla da sé (ADR 015): su Android, Chrome ne fa un'app
vera, con icona e notifiche, senza file da scaricare. Si è deciso di offrire **tutti e due** i modi.

**Decisione.**

1. **Il modo normale è "Installa Trillo"** dalla web app (ADR 015, punto 15): niente permessi speciali, niente
   firma, si aggiorna da sola.
2. **L'APK è un guscio senza codice** (`android/`): una *Trusted Web Activity*, cioè la web app aperta dal
   browser del telefono a tutto schermo, senza barra dell'indirizzo, con l'icona e le notifiche di Trillo.
   Attività e servizi vengono dalla libreria di Google `android-browser-helper`; nostro c'è solo il manifest.
   Non contiene chat, chiavi né il codice del team: solo l'indirizzo del server. Per questo aggiornare la web
   app aggiorna anche chi usa l'APK, e l'APK in sé cambia di rado.
3. **Usa il browser del telefono, con il suo archivio.** Chi ha già collegato Trillo in Chrome e poi installa
   l'APK ritrova le sue chat, se Chrome è il browser predefinito. Con un altro browser predefinito l'APK apre
   quello, e lì Trillo va collegato di nuovo. Se il browser non sa fare da Trusted Web Activity, Trillo si apre
   in una sua scheda (mai in una WebView nuda, che non ha né archivio né notifiche).
4. **Sito e app garantiscono l'uno per l'altra.** L'app dichiara il sito (`asset_statements`); il server
   dichiara l'app in `/.well-known/assetlinks.json`: nome del pacchetto (`app.trillo.android`) e impronta del
   certificato che la firma (`TRILLO_APK_FINGERPRINT`, messa dalla CI alla pubblicazione). Senza, Android mostra
   la barra dell'indirizzo. Con, i link al server (il QR del computer, una notifica) si aprono nell'app.
5. **La chiave di firma viene dal segreto degli aggiornamenti** (`TRILLO_UPDATE_SECRET`, ADR 010), con
   un'altra etichetta: `crates/trillo-update/src/apk.rs` ne ricava una chiave P-256 e un certificato sempre
   uguali, senza niente di casuale né orologi, e non li salva da nessuna parte. Android accetta un aggiornamento
   solo se firmato dallo stesso certificato, e il server garantisce per quell'impronta: devono uscire identici
   a ogni compilazione. Nessun segreto in più da custodire; la CI controlla che l'APK firmato porti proprio
   l'impronta che il server dichiara.
6. **Il server distribuisce l'APK** come distribuisce gli installer: la CI lo carica con il rilascio (nel
   manifesto firmato, piattaforma `android`) e chiunque lo scarica da `/api/v1/app/android`. È pubblico perché
   non contiene niente di riservato e si scarica prima di avere un account. La web app, su un telefono Android,
   lo propone in "Tu e impostazioni" sotto il tasto "Installa Trillo" (`/api/v1/app` dice se c'è e che versione è).

**Limiti noti.**

- **Mai compilato fuori dalla CI, mai installato.** Qui non c'è l'SDK di Android: sono provati la chiave e il
  certificato (con openssl e keytool), il server (con un file finto) e le schermate. Non: la compilazione con
  Gradle, l'installazione, la scomparsa della barra dell'indirizzo, le notifiche dall'APK.
- **Android chiede il permesso** di installare app da quel browser, e Play Protect può avvisare: è un'app
  fuori dal Play Store.
- **Le regole di Google sugli APK fuori dallo store** (verifica dello sviluppatore) valgono da settembre 2026
  in quattro paesi e sono annunciate per tutti nel 2027: da allora servirà registrare il pacchetto, oppure
  resterà la sola installazione dal browser.
- **Cambiare il segreto degli aggiornamenti cambia anche la firma**: chi ha l'APK dovrà disinstallarlo e
  reinstallarlo (le chat restano nel browser).
- **Cambiare l'indirizzo del server** richiede un APK nuovo: l'indirizzo è scritto dentro.
- Niente squillo a tutto schermo per le chiamate: arrivano come notifica, come nella web app.

**Alternative scartate.**

- *Un'app con una WebView propria.* Niente notifiche web, un archivio separato dal browser, e il motore
  aggiornato solo con il telefono.
- *Una chiave di firma custodita a parte (un keystore tra i segreti).* Un file binario da creare, caricare e
  non perdere mai; quella ricavata dal segreto si ricostruisce da sola.
- *Solo l'APK.* Più passaggi e più avvisi per lo stesso risultato dell'installazione dal browser.
