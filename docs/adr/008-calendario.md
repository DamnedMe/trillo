# ADR 008 · Riunioni come messaggi cifrati nella chat

**Stato:** accettata (dicembre 2026)

**Contesto.** Il calendario deve restare cifrato end-to-end come la chat, senza un secondo sistema di permessi
e senza che il server veda titoli, orari o partecipanti.

**Decisione.** Una riunione è un messaggio MLS della chat degli invitati (`Body::Event`). Spostamenti,
annullamenti e risposte sono altri messaggi (`EventUpdate`, `EventCancel`, `Rsvp`) che ogni dispositivo
applica al proprio archivio (`trillo-core/src/calendar.rs`). Solo chi ha creato la riunione può spostarla o annullarla.
Gli invitati sono i membri della chat; "Entra" apre la chiamata di quella chat.

**Alternative.** Una tabella di eventi sul server: più semplice da interrogare, ma il server vedrebbe tutto in chiaro.
Un formato iCalendar: inutile finché non serve esportare verso altri calendari.

**Conseguenze.** Il controllo dei conflitti vede solo le riunioni delle chat in cui sono anch'io: un collega può
avere impegni che non conosco. Gli orari viaggiano come istanti (millisecondi), quindi ognuno li vede nel proprio fuso.
