# ADR 012 · Adesivi generati con Nano Banana, ognuno con la propria chiave

**Stato:** accettata (dicembre 2026)

**Contesto.** Oltre alle emoji, in chat servono adesivi fatti al momento: si descrive un'idea e Nano Banana, il
generatore di immagini di Google, la disegna. Ogni persona usa la propria chiave personale delle API di Google,
con una guida per ottenerla senza fatica. Le immagini non sono nel piano gratuito di Google: ogni adesivo
generato costa qualche centesimo a chi ha messo la chiave, e Trillo deve dirlo chiaramente prima.

**Decisione.**

1. **Chiave personale, solo verso Google.** La chiave si inserisce in Trillo (selettore → "Adesivi" → "Nuovo" o
   l'ingranaggio) e resta in `impostazioni.toml` di quell'utente, come il codice del team. Viaggia soltanto
   nell'intestazione `x-goog-api-key` delle richieste a Google: né il server del team né i colleghi la vedono.
   "Rimuovi" la toglie dal computer.
2. **Guida e avviso sul costo.** La finestra "Adesivi con Nano Banana" (`ui/stickers.slint`) accompagna in
   quattro passi con i collegamenti giusti: aprire Google AI Studio, creare la chiave, attivare la fatturazione
   prepagata, incollare la chiave. L'avviso "Gli adesivi generati si pagano" è in evidenza, e la chiave si
   salva solo dopo aver spuntato "Ho capito: ogni adesivo che genero viene addebitato da Google sul mio
   account". La finestra "Nuovo adesivo" lo ricorda a ogni generazione. I prezzi li decide Google: Trillo
   indica l'ordine di grandezza e rimanda alla pagina dei prezzi e a quella della spesa.
3. **Due sole chiamate a Google** (`crates/trillo-stickers/src/gemini.rs`). `GET /v1beta/models` controlla la
   chiave ed elenca i modelli di immagini che può usare: è gratis. `POST /v1beta/interactions` con
   `response_format` di tipo immagine, quadrata, disegna l'adesivo: è l'unica che costa, parte solo quando la
   persona preme "Genera" (o "Rigenera") e mai due alla volta. Il modello predefinito è Nano Banana 2.1
   (`gemini-nano-banana-2.1`), quello che Google consiglia da ottobre 2026: circa 3 centesimi di dollaro a
   immagine, la metà del precedente (`gemini-3.1-flash-image`, in via di sostituzione). La persona può
   sceglierne un altro tra quelli della sua chiave, elencati con il consigliato in cima e i "Pro" in fondo. La
   richiesta porta `store: false`, così Google non conserva lo scambio (altrimenti lo terrebbe fino a 55
   giorni), e chiede il minimo di "ragionamento" prima del disegno (`thinking_level: minimal`): non si può
   spegnere e si paga, e per un adesivo non ne serve di più. Se un modello rifiuta un'impostazione con un
   errore 400, la richiesta viene ripetuta con meno impostazioni (una richiesta rifiutata non si paga). Dalla
   risposta si prende solo l'immagine finale (`model_output`), mai le bozze che il modello mostra mentre
   ragiona. Gli errori di Google diventano frasi in italiano che dicono cosa fare (chiave sbagliata, credito
   finito, troppe richieste, richiesta rifiutata).
4. **Sfondo trasparente fatto da noi.** I modelli non disegnano la trasparenza: l'adesivo viene chiesto su un
   verde piatto, con un contorno bianco, in uno di quattro stili (`prompt.rs`), e lo sfondo viene tolto in
   `cutout.rs`. Il colore di fondo si legge dalla cornice dell'immagine, si toglie tutto ciò che è di quel
   colore e tocca la cornice (più i buchi chiusi), e lungo il bordo ogni pixel viene separato in colore del
   soggetto e trasparenza, così non resta un alone verde. Il risultato è rifilato e ridotto a un PNG di 512
   pixel, di solito sotto i 200 KB. Se l'immagine non ha uno sfondo uniforme resta intera.
5. **Un nuovo tipo di messaggio.** `Body::Sticker { file, label }` (`trillo-core/src/content.rs`): il file è
   cifrato come ogni altro allegato, quindi anche gli adesivi sono end-to-end. Il file si carica una volta sola:
   ogni invio successivo manda solo il messaggio, che punta allo stesso file. L'etichetta è la descrizione
   scritta da chi l'ha generato e serve a chi usa uno screen reader.
6. **Raccolta personale.** I propri adesivi stanno in `adesivi/miei/` accanto alle chat, con un indice che ne
   tiene l'ordine (l'ultimo usato per primo). Un adesivo ricevuto si aggiunge ai propri dal menu del messaggio,
   senza generare nulla e quindi gratis. Toglierne uno dalla raccolta non tocca i messaggi già inviati.
7. **Quello che arriva si controlla** (`picture.rs`, `src/stickers.rs`). Un adesivo ricevuto viene mostrato
   solo se è un PNG, pesa al massimo 2 MB e misura al massimo 1024 pixel per lato; il nome del file non può
   uscire dalla cartella. Gli adesivi delle chat sono tenuti in `adesivi/ricevuti/` (i 300 più recenti) e
   decodificati alla misura esatta in cui sono disegnati, su un thread a parte.
8. **Niente attese forzate, niente adesivi persi.** Mentre Nano Banana disegna la finestra si può chiudere:
   quando l'adesivo è pronto finisce da solo tra i propri, con un avviso. Un adesivo già disegnato, e quindi
   già pagato, non si perde con un clic fuori dalla finestra né se il salvataggio fallisce.

**Provare senza chiave.** `tools/finto-nano-banana.py` è un finto servizio di Google senza dipendenze; con
`TRILLO_GEMINI_URL=http://127.0.0.1:8791/v1beta` Trillo parla con lui (la variabile vale solo per indirizzi di
questo computer). Alcune parole nella chiave o nella descrizione fanno rispondere come Google quando qualcosa
non va: sono elencate in cima al file. Il solo ritaglio si prova con
`cargo run -p trillo-stickers --example cutout -- immagine.png adesivo.png`.

**Alternative.** Una chiave unica del team sul server: paga uno per tutti e la chiave starebbe sul server.
Un modello di immagini sul computer: troppo pesante per un'app leggera. Togliere lo sfondo con un modello di
segmentazione: decine di megabyte in più per un risultato che il verde piatto dà già. Custodire la chiave nel
portachiavi del sistema: possibile in seguito, oggi sta nel file delle impostazioni dell'utente (su Linux
leggibile solo da lui).

**Conseguenze.** Chi non mette una chiave usa comunque gli adesivi dei colleghi. Trillo non conosce il prezzo
esatto né la spesa: li mostra Google. Le versioni di Trillo precedenti agli adesivi mostrano questi messaggi
come non supportati. Come per gli altri file, quello di un adesivo resta sul server anche dopo che il messaggio
è stato eliminato. Se Google cambia nomi dei modelli o formato delle risposte si interviene in `gemini.rs`, le
cui prove usano risposte d'esempio prese dalla documentazione. La richiesta è scritta sulla documentazione di
Google (guida alle immagini e riferimento dell'Interactions API, lette a dicembre 2026) e provata contro il
finto servizio: la prima generazione con una chiave vera è la verifica che manca, da fare a mano perché costa.
