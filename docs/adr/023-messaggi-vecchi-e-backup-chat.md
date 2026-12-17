# ADR 023 — Messaggi vecchi fuori dal server, backup delle chat

**Stato:** accettato (2026-12-17). Provato qui con due server locali (`wrangler dev`, uno con i messaggi che
durano due secondi) e con test sul backup e sul ripristino. **Non provato** su Windows né con una cartella
davvero sincronizzata da Drive o MEGA.

**Contesto.** Dopo i file (ADR 022) Damian ha chiesto di liberare il server anche dai messaggi più vecchi di
30 giorni, salvandoli nella stessa cartella di backup. Il server tiene ogni messaggio cifrato per sempre
(1-2 KB l'uno: centinaia di MB l'anno per cinque persone, su un limite gratuito di pochi GB).

Un backup dei messaggi *del server* sarebbe inutile: MLS cambia le chiavi man mano, apposta perché un
messaggio vecchio non si possa più decifrare. La copia leggibile è l'archivio di ogni dispositivo.

**Decisione.**

1. **Il server toglie i messaggi vecchi già ricevuti da tutti.** Ogni `GET /api/v1/events?after=N` dice al
   server che quel dispositivo ha tutto fino a N (`device_seen`). Al massimo una volta l'ora il server
   cancella i messaggi (solo `kind: application`) più vecchi di 30 giorni che tutti i dispositivi in uso
   hanno già. Un dispositivo che non si fa sentire da 30 giorni non trattiene gli altri. Restano sempre le
   modifiche dei gruppi (commit, welcome) e gli altri eventi: pesano poco e senza di loro un dispositivo
   non potrebbe più seguire i gruppi (`team/pruning.rs`).
2. **Backup delle chat con password.** In Impostazioni > File, sotto la cartella del backup, si sceglie una
   password (almeno 8 caratteri). Il PC tiene la chiave che ne deriva (Argon2id, con l'account come sale),
   non la password. Subito, e poi una volta al mese, scrive `Trillo chat.backup` nella cartella: l'intero
   archivio (la stessa copia che riceve un dispositivo appena collegato, ADR 014), compresso e cifrato con
   quella chiave. Il backup precedente resta come `Trillo chat (precedente).backup`.
3. **Ripristino.** Su un altro PC dello stesso account si scrive la stessa password e si sceglie
   "Ripristina…": Trillo aggiunge i messaggi e le chat che mancano, senza toccare quello che c'è già.

**Conseguenze.** Un dispositivo rimasto spento più di 30 giorni trova sul server solo i messaggi recenti:
quelli prima li recupera dal backup delle chat (o dalla cronologia di un altro suo dispositivo, collegandolo
di nuovo). Con molti messaggi persi nello stesso gruppo, MLS potrebbe non riuscire a decifrare i successivi
finché il gruppo non cambia (un membro entra o esce). Chi perde la password non può rileggere i backup già
scritti: ne sceglie una nuova e il backup successivo usa quella.
