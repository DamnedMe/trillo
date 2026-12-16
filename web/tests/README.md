# Prove della web app

Le prove aprono la web app in Chromium così come la serve il server di Trillo.

```sh
# 1. la web app
cd web && npm ci && npm run build
# 2. il server locale (in un altro terminale; serve un file .dev.vars, vedi deploy/cloudflare.md)
cd apps/trillo-worker && npx wrangler@4 dev --port 8787
# 3. le prove
cd web && TRILLO_TEST_SECRET=<codice del team di prova> npm test
```

- `diagnosis.spec.ts`: la pagina "Verifica del telefono" (`/?verifica`) passa tutti i controlli e l'archivio resta
  dopo aver ricaricato.
- `app.spec.ts`: le schermate. Una persona nuova entra con il codice del team, apre una chat con un "computer" vero
  e riceve la risposta; il tema scelto e le chat restano dopo aver ricaricato. Poi un telefono si collega
  dall'indirizzo di un codice QR (`/#collega=…`), scrive come la stessa persona e si scollega da solo. Senza
  `TRILLO_TEST_SECRET` vengono saltate.
- `chat.spec.ts`: un browser si registra e scambia messaggi cifrati con un "computer" vero
  (`crates/trillo-core/examples/peer.rs`). Senza `TRILLO_TEST_SECRET` viene saltata.
- `rich.spec.ts`: due telefoni, ognuno col suo archivio, si scambiano dalle schermate tutto ciò che una chat
  contiene: risposta, reazione, modifica, foto, file (riscaricato e confrontato), messaggio vocale (registrato
  dal microfono finto di Chromium e riascoltato), sondaggio, riunione con risposta e calendario, inoltro,
  eliminazione; poi una chat fissata in alto. Senza `TRILLO_TEST_SECRET` viene saltata.
- `call.spec.ts`: le chiamate. Senza un server delle chiamate (il caso normale, qui e nella prova che blocca la
  pubblicazione): chi chiama legge che il server non si raggiunge, e nessuno squilla. Con
  `TRILLO_TEST_LIVEKIT=ws://127.0.0.1:7880`, cioè con un LiveKit in modalità sviluppo
  (`docker run --network host livekit/livekit-server --dev`) e il server di Trillo avviato con
  `LIVEKIT_API_KEY=devkey`, `LIVEKIT_API_SECRET=secret` e `--var LIVEKIT_URL:ws://127.0.0.1:7880`: due telefoni
  con la fotocamera finta di Chromium si chiamano con il video, cifrati, e ognuno deve vedere l'altro.
  (Chromium chiede un permesso prima che una pagina parli con un altro server sulla stessa macchina: la prova
  lo dà, `local-network-access`. Un telefono vero parla con un server pubblico e non lo incontra.)
- `link.spec.ts`: un browser si collega, con il codice del QR, all'account di quel "computer" e scrive come la
  stessa persona (ADR 014). Senza `TRILLO_TEST_SECRET` viene saltata.
- `push.spec.ts`: le notifiche (ADR 015). La prova fa da servizio di notifiche: un telefono attiva le notifiche
  e va fuori schermo, un altro gli scrive, e ciò che il server manda viene aperto con la chiave del browser
  (una decifratura scritta a parte, con `node:crypto`), controllato nella firma del lasciapassare e nel testo
  (il nome di chi scrive, mai il messaggio), poi consegnato al service worker, che deve mostrarlo. Il server va
  avviato con `--var TRILLO_PUSH_LOCAL:1`: senza, rifiuta un servizio di notifiche su `127.0.0.1` (è un'impostazione solo per le prove: sul server vero non
  va messa). Senza
  `TRILLO_TEST_SECRET` viene saltata.
- `home.spec.ts`: l'iPhone (un Chromium che si presenta come tale). In Safari la pagina del QR manda alla
  schermata Home e prepara l'icona con il codice; l'icona prova un codice una volta sola; un'icona senza codice
  si collega incollandolo, e alla fine propone le notifiche.
- `widget.spec.ts`: i widget della home. Dall'ultima scheda «Scegli» si spegne, riaccende e sposta in su
  «Il team adesso»; la scelta resta dopo aver ricaricato, e una pressione lunga su un widget apre lo stesso foglio.
- `install.spec.ts`: Android. La prova fa la parte del browser che dice "questa pagina si può installare": la
  home lo propone una volta, un no viene ricordato, e la voce resta nelle impostazioni, insieme al link per
  scaricare l'APK quando il server ne ha uno.
- `links.spec.ts`: un link scritto da un telefono diventa cliccabile; l'anteprima compare sopra il campo, la X
  la toglie, e inviata arriva all'altro telefono come tessera con l'immagine (ADR 017). La risposta del server
  è finta: qui non si raggiungono siti veri. Senza `TRILLO_TEST_SECRET` viene saltata.
- `fakes.ts`: un finto abbonamento alle notifiche, per le prove che non ne hanno uno vero.

`TRILLO_CHROMIUM` indica un Chromium già installato, se non si vuole scaricare quello di Playwright
(`npx playwright install chromium`).

`npx playwright test --project=webkit` ripete la verifica nel WebKit di Playwright (`safari.spec.ts`): non è il
Safari di un iPhone, ma è il parente più vicino che gira su Linux. La prova gli dà un profilo che resta su disco:
senza, WebKit si comporta come in navigazione privata e lo spazio per l'archivio non esiste. La CI la esegue senza
bloccare la pubblicazione.
