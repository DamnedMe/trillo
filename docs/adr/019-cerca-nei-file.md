# ADR 019 — Cercare tra i file di una chat

**Stato:** accettato (2026-12-16). Provato qui su PC (Xvfb, server locale, PDF e testi veri, un PDF rotto, un
file più vecchio dei 120 messaggi sullo schermo). **Non provato** su Windows né sul telefono, che per ora non
ha il widget dei file.

**Contesto.** Il widget "File condivisi" mostrava solo gli ultimi file della chat aperta, presi dai messaggi
sullo schermo. Damian ha chiesto di poter cercare tra i file condivisi. Tra le tre proposte grafiche (lavagne
"Cercare tra i file") ha scelto la **C**: il widget resta piccolo, con gli ultimi tre file e il pulsante
"Cerca tra tutti i file", che apre un pannello grande sopra la chat.

**Decisione.**

1. **Tutti i file, non solo quelli sullo schermo.** `Store::files` legge dall'archivio locale ogni messaggio
   di tipo file della chat ancora presente (quelli eliminati per me non tornano), dal più recente.
2. **Il pannello** (`ui/files.slint`, globale `Fil`) cerca nel nome del file e in chi l'ha mandato, senza
   badare a maiuscole, accenti e trattini bassi; ogni parola scritta deve trovarsi da qualche parte. Filtri:
   tipo (Documenti, Immagini, Video, Altro), persona, "Anche dentro i file". La parte trovata è evidenziata.
3. **Le parole dentro i file** si leggono solo sul PC, solo quando servono (c'è una parola da cercare e il
   filtro è acceso): PDF e file di testo fino a 25 MB, scaricati e decifrati come quando si aprono. Restano in
   memoria per la sessione, mai su disco, e il server non vede niente della ricerca. Ogni risultato trovato
   dentro mostra dove: "a pagina 3" in un PDF, "riga 12" in un testo, con le parole intorno.
4. **I PDF si leggono in un processo a parte** (lo stesso programma avviato con `--testo-pdf`, crate
   `pdf-extract`): un PDF rotto può far andare in panico il lettore, e la versione rilasciata si chiude al
   primo panico. Nel processo figlio chiude solo il figlio; dopo 20 secondi viene fermato.
5. **"Vai al messaggio"** chiude il pannello e porta il messaggio a un terzo dell'altezza della chat; se è più
   vecchio dei messaggi sullo schermo, lo schermo di quella chat si allunga fino a lì (`Command::Reach`).

**Limiti.** Word, Excel e PowerPoint si trovano per nome, non per quello che c'è dentro. I PDF fatti solo di
immagini (scansioni) non hanno parole da leggere. Le parole lette si perdono alla chiusura di Trillo: la
prima ricerca dopo l'avvio riscarica i documenti della chat.
