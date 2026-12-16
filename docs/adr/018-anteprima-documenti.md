# ADR 018 — I documenti si leggono dentro Trillo, senza salvarli

**Stato:** accettato (2026-12-15). Provato qui su PC (Xvfb, un preventivo PDF vero di due pagine e un CSV) e fra
due telefoni (Playwright, `web/tests/rich.spec.ts`: un file di testo e un PDF disegnato). **Non provato** su un
telefono vero né su Windows.

**Contesto.** Un file che non era foto né video si poteva solo salvare. Damian ha chiesto di poterlo vedere in
anteprima senza scaricarlo per forza.

**Decisione.**

1. **Cosa si legge.** PDF e file di testo (txt, md, csv, json, log, codice...): le regole stanno in
   `crates/trillo-docs` (`kind`), copiate in `web/src/docs/kind.ts`. HTML e SVG si mostrano come testo, mai
   eseguiti. Word, Excel e gli altri restano da salvare: per leggerli servirebbe una suite da ufficio intera.
2. **Un solo lettore di PDF, scritto in Rust: hayro** (Apache-2.0/MIT, senza codice `unsafe`, nessun binario da
   distribuire). Il PC lo usa direttamente, su un thread suo. Il telefono lo carica come un piccolo file
   WebAssembly a parte (`trillo_docs_bg.wasm`, circa 1,5 MB compresso), **scaricato solo quando si apre un
   PDF**, in un worker suo: un PDF che lo manda in crisi rompe solo quel worker, non la chat. Scartato pdf.js:
   un secondo lettore, diverso da quello del PC, e JavaScript di terzi in più sulla pagina.
3. **Pagina per pagina.** Si disegnano solo le pagine sullo schermo e quelle vicine, alla larghezza a cui si
   vedono; quelle lontane si lasciano andare. Un PDF di cento pagine pesa come uno di tre.
4. **Il file resta in memoria.** Scaricato e decifrato dal motore come sempre, non finisce su disco; "Salva"
   (in alto a destra) lo scrive dove si vuole.
5. **Aspetto.** Come il visore delle foto: fondo nero, titolo con tipo, pagine e peso, Salva e Chiudi. Le pagine
   sono fogli bianchi con un'ombra; in basso una pillola "Pagina 3 di 12" con lo zoom (50%–300%). Il testo sta
   su un foglio (scuro nel tema scuro), con un carattere a larghezza fissa per CSV e codice.

6. **CSV come tabella** (chiesto da Damian il 2026-12-16). Un file `.csv`/`.tsv` con almeno due colonne si
   mostra come tabella: la prima riga è l'intestazione, il separatore (`;` dell'Excel italiano, `,` o tab) si
   sceglie dalla prima riga, le virgolette si rispettano, le colonne di numeri, importi e date vanno a destra.
   Al massimo 1000 righe e 60 colonne; una cella mostra la sua prima riga. Regole in `trillo-docs` (`table`),
   copiate in `web/src/docs/kind.ts` (`readTable`).
7. **Impostazioni > File, sul PC** (chiesto da Damian il 2026-12-16). Per PDF, testo e tabelle, altri
   documenti si sceglie: l'anteprima di Trillo (o "chiedi dove salvarli" per gli altri), il programma del
   computer, o un programma scelto a mano. Nel visore c'è anche "Apri con il programma del computer". Per
   aprirlo fuori, il file viene decifrato in una cartella di Trillo nei file temporanei, svuotata a ogni avvio,
   con il nome ripulito e **solo per un elenco di estensioni di documenti** (`opener.rs`): programmi, script
   (anche `.js`, `.bat`, `.ps1`), collegamenti e pagine web non si passano mai al computer, si salvano. Sul
   telefono non c'è scelta: il browser non può aprire app a piacere; "Scarica" passa il file al telefono.
8. **Copiare il testo** (chiesto da Damian il 2026-12-16). Nei PDF `trillo-docs` (`words.rs`) legge da hayro
   ogni glifo con il suo carattere e la sua posizione, compreso il testo invisibile delle scansioni con OCR, e
   li mette in ordine di lettura (righe per altezza, spazi dove il vuoto supera ~0,18 della grandezza). Sul PC
   si trascina per evidenziare, doppio clic prende la parola, Ctrl+A tutto, Ctrl+C o il pulsante in alto copia
   (senza selezione copia tutto). Nelle tabelle si trascina su un rettangolo di celle e si copia separato da tab,
   così si incolla in Excel. Sul telefono un livello di testo invisibile sopra la pagina (come pdf.js) usa la
   selezione del browser. Una scansione senza OCR non ha testo: lo dice.
9. **Scaricare senza aprire** (scelta A sul canvas). Sul file in chat c'è una freccia: la scheda apre
   l'anteprima, la freccia salva e basta. Sul PC va nella cartella Download senza chiedere (mai sovrascrive:
   "nome (2).pdf"), mostra un giro mentre scarica, poi la spunta e "Salvato in … · Mostra nella cartella".
   Il menu del clic destro ha "Scarica" e "Salva con nome…". Sul telefono la freccia passa il file al browser.

**Limiti.** I PDF protetti da password non si aprono (lo dice e invita a salvarli). Del testo si mostrano i
primi 512 kB. Il PC usa ancora la release con `panic = "abort"`: un PDF che facesse andare in panico hayro
chiuderebbe l'app (hayro è provato su oltre 1500 PDF dei test di pdf.js e PDFBox).
