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

**Limiti.** I PDF protetti da password non si aprono (lo dice e invita a salvarli). Del testo si mostrano i
primi 512 kB. Il PC usa ancora la release con `panic = "abort"`: un PDF che facesse andare in panico hayro
chiuderebbe l'app (hayro è provato su oltre 1500 PDF dei test di pdf.js e PDFBox).
