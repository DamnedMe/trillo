# ADR 011 · Emoji a colori, uguali su Windows e Linux

**Stato:** accettata (dicembre 2026)

**Contesto.** In una chat le emoji devono esserci: nel testo, come reazioni, con un selettore comodo e la
ricerca in italiano. Slint disegna ogni carattere con il primo font che lo contiene e non ha un font emoji
suo: su Linux finivano in un font a pixel in bianco e nero, su Windows in quello di sistema, diverso dal resto
del team.

**Decisione.**

1. **Font incluso.** L'app porta con sé Noto Color Emoji (2.047, Unicode 16, licenza SIL OFL 1.1). All'avvio lo
   scrive una volta in `font/` accanto ai dati e lo indica a Slint con `SLINT_FONT_PATH`, prima di creare
   qualsiasi finestra (`apps/trillo-desktop/src/emoji_font.rs`). Da lì ogni testo e ogni campo mostra le emoji
   a colori, in linea, identiche sui due sistemi. Inter e Space Grotesk contenevano 21 caratteri che sono anche
   emoji (❤, ☀, ⚠…): sono stati tolti dalle loro mappe, altrimenti restavano neri (`ui/fonts/README.md`).
2. **Elenco in italiano.** `assets/emoji-it.tsv` ha 1.906 emoji con nome e parole chiave in italiano, prese dai
   dati CLDR di Unicode tramite il pacchetto `emojibase-data` (MIT) con `tools/emoji-data.py`. La ricerca ignora
   maiuscole e accenti e mette prima i nomi che iniziano con il testo scritto (`src/emoji.rs`).
3. **Selettore** (`ui/emoji.slint`, `src/picker.rs`): ricerca, "Recenti" e nove gruppi. Dal composer inserisce
   nel punto del cursore e resta aperto; Invio prende la prima trovata e torna a scrivere. Le ultime usate sono
   in `emoji-recenti.txt` accanto alle chat.
4. **Reazioni.** La faccina accanto a un messaggio (o il tasto destro) offre sei reazioni rapide e "+" per
   tutte le altre. Sotto il messaggio ogni reazione è una pastiglia con il conteggio: un clic aggiunge la
   propria o la toglie, il puntatore mostra chi l'ha messa. Il doppio clic resta un 👍.
5. **Emoji da sole.** Un messaggio di sole emoji (fino a sei) è mostrato grande, senza fumetto.

**Alternative.** Font di sistema (Segoe UI Emoji, Noto se installato): nessun peso in più, ma aspetto diverso
tra colleghi e nessuna garanzia su Linux. Immagini al posto del testo (Twemoji): non entrano in un campo di
testo di Slint. Un font emoji vettoriale più leggero (COLRv1): Slint oggi disegna solo quelli a bitmap.

**Conseguenze.** L'app pesa circa 10 MB in più e usa circa 10 MB di memoria in più. Le varianti di carnagione
si leggono ma non si scelgono ancora dal selettore. Quando esce una nuova versione di Unicode: sostituire il
font, cambiare il nome del file in `emoji_font.rs` e rigenerare l'elenco con `tools/emoji-data.py`.
