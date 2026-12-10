# ADR 010 · Aggiornamenti automatici firmati

**Stato:** accettata (dicembre 2026)

**Contesto.** Chi usa Trillo non deve scaricare a mano ogni versione. Il repository è privato, quindi le app
non possono leggere i rilasci di GitHub, e un aggiornamento è codice che gira sui PC di tutti: deve arrivare
solo da noi.

**Decisione.** Un tag `vX.Y.Z` fa partire il rilascio nella CI:

1. La CI compila gli installer e, con `trillo-release publish`, li carica sul server del team
   (`PUT /api/v1/updates/files/{sha256}`) insieme a un manifesto firmato (`POST /api/v1/updates`):
   versione, novità (`NOVITA.txt`), SHA-256 e dimensione di ogni installer.
2. La firma è Ed25519. La chiave privata deriva dal segreto GitHub `TRILLO_UPDATE_SECRET`; la parte pubblica
   è compilata nell'app (`TRILLO_UPDATE_PUBKEY`) e data al server. Il server accetta caricamenti solo con
   quella firma; l'app controlla da sé la firma del manifesto e lo SHA-256 del file scaricato.
3. L'app installata chiede il manifesto poco dopo l'avvio e poi ogni sei ore (`apps/trillo-desktop/src/update.rs`).
   Se c'è una versione più nuova la scarica in `aggiornamenti/` e mostra "Aggiorna a X.Y.Z" in alto.
   Al clic, o al prossimo avvio, passa la mano all'installer (`trillo-setup --update`), che aspetta la chiusura
   dell'app, la sostituisce con le stesse scelte di prima e la riavvia.

Il codice comune (manifesto, firma, confronto delle versioni) è in `crates/trillo-update`.

**Alternative.** Rilasci di GitHub letti dall'app: servirebbe un token nel client o un repository pubblico.
Cloudflare R2 per i file: comodo, ma chiede una carta di credito; gli installer (circa 30 MB) stanno nel
database del Durable Object come i file della chat, e ogni rilascio cancella i file del precedente.

**Conseguenze.** Un server compromesso può negare gli aggiornamenti ma non falsificarli. Chi perde
`TRILLO_UPDATE_SECRET` deve cambiarlo e far reinstallare l'app a mano una volta (la chiave pubblica è dentro
l'app). Le copie avviate dall'archivio, senza installer, non si aggiornano da sole. Per pubblicare: aggiornare
`version` in `Cargo.toml` e `NOVITA.txt`, poi `git tag vX.Y.Z && git push origin vX.Y.Z`, oppure creare il
rilascio `vX.Y.Z` su `main` dalla pagina "Releases" di GitHub: in entrambi i casi è il tag ad avviare la CI.
