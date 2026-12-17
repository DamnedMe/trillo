# ADR 022 — File: consegna e cancella, recupero, backup

**Stato:** accettato (2026-12-17). Provato qui su Linux con un server locale (`wrangler dev`) e tre account
finti; il backup e il ripristino da una cartella sono provati in un test. **Non provato** su Windows né con
una cartella sincronizzata da Google Drive o MEGA (per Trillo è una cartella come un'altra).

**Contesto.** Damian temeva che lo spazio gratuito si saturasse subito. I 50 GB di cui si parlava sono il
traffico delle chiamate su LiveKit, non i file: i file stanno nel database del Durable Object del team, che
nel piano gratuito di Cloudflare ha 5 GB per account (la documentazione dice anche 1 GB per oggetto, e il
team è un oggetto solo). Trillo non cancellava mai un file. Damian ha scelto (2026-12-17):

- **consegna e cancella**, come WhatsApp;
- un **backup** mensile in una cartella del suo PC, che può essere una cartella di Google Drive o MEGA;
- per i file **oltre i 50 MB**, un pulsante che apre **SwissTransfer** (gratuito, senza account, fino a
  50 GB). SwissTransfer non ha un'API pubblica: il caricamento automatico è stato scartato.

**Decisione.**

1. **Il server tiene un file finché serve.** Un file mandato in una chat (`POST /api/v1/blobs?chat=`) aspetta
   i "PC" dei membri, cioè i dispositivi che hanno detto di tenere una copia di ogni file
   (`POST /api/v1/files/keeper`: l'app desktop sì, il telefono no). Quando l'hanno scaricato tutti, dopo
   un'ora di margine il server lo cancella; in ogni caso dopo 30 giorni. Se qualcuno nella chat non ha
   ancora un PC che tiene i file (solo telefono, o una versione vecchia), il file resta 30 giorni.
   Le foto profilo, le foto dei gruppi, gli adesivi e i file delle versioni precedenti non hanno una chat:
   restano come prima. La pulizia gira a ogni caricamento e a ogni download (`team/files.rs`).
2. **Ogni PC tiene una copia.** Il motore del PC scarica in sottofondo i file dei messaggi che arrivano (e
   all'avvio quelli dei messaggi già in archivio) nella cartella `file` dei dati di Trillo, ancora cifrati.
   Aprire un file legge prima la copia locale: niente rete.
3. **Recupero dai colleghi.** Chi trova un file sparito dal server manda nella chat un messaggio invisibile
   `FileWanted`; i dispositivi di chi l'aveva mandato, se ne hanno la copia, lo ricaricano solo per quel
   dispositivo (7 giorni al massimo) e rispondono con `FileAgain`, che dice dove ritrovarlo. Dopo un'ora
   senza risposta si chiede di nuovo, e allora risponde qualunque PC che l'abbia; al massimo cinque volte,
   sempre più distanziate. Così funziona anche per il telefono, che non tiene copie.
4. **Inoltrare un file** (`POST /api/v1/blobs/{id}/share?chat=`) lo fa aspettare anche i PC della nuova chat;
   se è già sparito, il PC che inoltra lo ricarica dalla sua copia.
5. **Backup mensile.** In Impostazioni > File, "Backup dei file": una cartella scelta da chi usa il PC. Finito
   un mese, Trillo ne scrive l'archivio, `Trillo file AAAA-MM.tar`, e lo riscrive (al massimo ogni ora) se
   arriva tardi un file di quel mese. Il mese in corso aspetta la fine: i suoi file sono ancora sul server,
   e un cloud ricaricherebbe tutto l'archivio a ogni cambiamento. I file sono ancora
   cifrati: chi apre la cartella (o il cloud che la sincronizza) non legge nulla. Le chiavi sono nei
   messaggi. Un file che manca nella copia locale si cerca anche lì: su un PC nuovo con la stessa cartella
   sincronizzata, i file tornano senza chiedere a nessuno. Il backup contiene i file delle chat di chi lo fa.
6. **Compressione prima della cifratura.** Testi, tabelle, CSV e simili vengono compressi (deflate) se
   diventano almeno il 10% più piccoli; foto, video, PDF, zip e documenti Office no (sono già compressi).
   Il riferimento al file lo segnala (`deflate`). Una versione di Trillo precedente vedrebbe il file
   compresso: per questo conta che tutti aggiornino.
7. **Oltre i 50 MB:** sul PC una finestra propone "Apri SwissTransfer", sul telefono una domanda; il link
   incollato in chat arriva con l'anteprima, come ogni link.

**Conseguenze.** Lo spazio sul server dipende da quanto si manda in 30 giorni, non da tutta la storia. Il
consumo si legge ogni giorno dall'avviso già attivo (`consumo.yml`, soglia 0,8 GB). Un dispositivo che
resta spento più di 30 giorni recupera i file dai colleghi (o dal backup) quando si riaccende.
