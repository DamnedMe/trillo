# ADR 024 — I video si guardano dentro Trillo

**Stato:** accettato (2026-12-17). Provato qui su Linux (Xvfb, server locale, video veri fatti con ffmpeg:
tre clic di fila aprono un solo lettore). Su Windows il lettore di Media Foundation è stato provato una volta
su una macchina Windows di GitHub con le prove di `crates/trillo-media/src/video/tests.rs` e i video di
`crates/trillo-media/tests/data` (H.264 e AAC, salto a metà, video in piedi girato giusto). Lì Media
Foundation non applica la lista di montaggio degli MP4: la prima immagine può dire 160 ms invece di zero;
il suono segue la stessa linea del tempo, quindi restano allineati. L'app vera su Windows non è ancora stata
vista girare, e le casse non sono provate da nessuna parte (qui non ce ne sono).

**Contesto.** Sul PC un clic su un video lo apriva nel lettore del computer. Ogni clic ne apriva un'altra
finestra, e Damian ha chiesto un lettore dentro Trillo, che si apra una volta sola.

**Decisione.**

1. **Lo stesso riquadro grande delle foto.** Un clic sul video apre subito la vista grande ("Carico il
   video…"), che copre la finestra: altri clic sullo stesso video non possono aprirne un secondo, e un clic
   sul video già aperto non fa niente. Sotto il video: play/pausa, il tempo, la barra per spostarsi, l'audio
   sì/no. Un clic sull'immagine mette in pausa, fuori chiude (come per le foto). Tasti: spazio o K
   play/pausa, frecce ±5 secondi, M audio, Esc chiude. Copia e Salva restano in alto.
2. **Nessun decodificatore nostro.** Un decodificatore video dentro l'app peserebbe più di tutta l'app.
   Si usa quello che il computer ha già (`trillo_media::video`):
   - **Windows:** Media Foundation (il lettore sorgente, come per la webcam), che legge H.264 e AAC sempre,
     HEVC, VP9 e AV1 quando ci sono le estensioni gratuite dello Store (sulla maggior parte dei PC). Le
     immagini escono già in RGB32; girare i video in piedi, rimpicciolire e adattare l'audio alla
     frequenza delle casse lo fa Trillo.
   - **Linux:** il programma `ffmpeg` (c'è su ogni desktop che riproduce video; su CachyOS di sicuro) che
     scrive immagini e suoni grezzi in due tubi. Legge tutto quello che registra un telefono e gira da solo
     i video in piedi.
   - Se non ci riesce (manca ffmpeg, manca il codec di un formato su Windows), il video si apre nel lettore
     del computer, una volta, e un avviso lo dice.
3. **Due letture, un orologio.** Un thread legge le immagini, un altro il suono, ognuno con il suo lettore
   (gli oggetti di Media Foundation restano sul thread che li ha creati). Le immagini arrivano al massimo
   3 alla volta, grandi al massimo quanto la finestra (e mai oltre 1920×1080). L'interfaccia chiede ogni
   12 ms l'immagine del momento; il suono va alle casse con `cpal` e viene tagliato o trattenuto se si
   allontana di più di 80 ms dall'orologio, così audio e video non si separano. Spostarsi nella barra fa
   ripartire le due letture dal punto scelto.
4. **Cosa resta.** La copia decifrata resta nella cartella temporanea di Trillo, svuotata a ogni avvio
   (come prima). Il telefono non cambia: lì i video si salvano.

**Conseguenze.** Nessuna dipendenza nuova nel peso dell'app (`windows` e `cpal` c'erano già). Su Linux
serve ffmpeg installato per guardarli dentro Trillo. Un video di un formato che Windows non sa leggere
apre ancora il lettore esterno.
