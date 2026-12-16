# ADR 020 — Agenti di intelligenza artificiale (server MCP)

**Stato:** accettato (2026-12-16). Provato qui su Linux: test end-to-end con tre account veri su un server
locale (`wrangler dev`) e un agente che parla HTTP come Claude Code; l'app vera in Xvfb con le schede di
revisione e la pagina delle impostazioni. **Non provato** su Windows né con Claude Code, Codex, Cursor o VS Code
veri.

**Contesto.** Damian ha chiesto un MCP per Trillo, "così che si possa controllare e accedere ai messaggi da
agente", con almeno le funzioni dell'MCP di RustyTeams (il client leggero di Microsoft Teams,
github.com/danieldaeschle/rusty-teams).

**Decisione.**

1. **Il server sta dentro l'app per PC** (crate `trillo-mcp`), non sul server del team: i messaggi sono cifrati
   end-to-end e solo i dispositivi li leggono. Ascolta solo su `127.0.0.1` (porta 47615, cambiabile), con un
   codice segreto (`Authorization: Bearer …`) e i controlli di `Host` e `Origin` contro le pagine web. Protocollo
   MCP "streamable HTTP" con la libreria ufficiale `rmcp`. Ogni lettura e scrittura passa dal motore dell'app
   (`Command::Agent`), lo stesso `Client` della finestra: niente seconda copia delle chiavi MLS.
2. **Spento finché l'utente non lo accende** (Impostazioni > Agenti). Lì sceglie: quali chat vede (nessuna,
   alcune, tutte: le altre per l'agente non esistono), se può scrivere, se ogni scrittura aspetta il suo OK
   ("Rivedi prima di inviare", acceso di base), se vede il calendario, se programma riunioni. Il codice
   segreto si copia, si cambia, e i comandi per collegare Claude Code (comando da incollare), Codex (scritto
   in `~/.codex/config.toml`), Cursor e VS Code (link di installazione) sono pronti.
3. **Revisione:** quello che l'agente vuole scrivere compare come scheda sopra la casella del messaggio della
   chat: *Invia*, *Modifica tu* (il testo passa nella casella), *Chiedi modifiche* (l'agente riceve la richiesta
   e riscrive), *Scarta*. Un messaggio per chat alla volta (il nuovo sostituisce il vecchio). L'agente può
   chiedere di scrivere da solo in una chat per 5-480 minuti: la scheda lo propone, e una barra "Gli agenti
   scrivono qui senza chiederti fino alle …" ha *Ferma*. Se la finestra non è davanti arriva una notifica.
4. **Strumenti (18).** Come RustyTeams: `list_chats`, `read_messages`, `recent_messages`, `search_messages`,
   `get_image`, `write_message` (risposte, fino a 4 immagini, richiesta di scrivere da solo), `add_reaction`,
   `wait_for_event`, `list_meetings`, `find_availability`, `create_meeting`. In più: `list_people` (presenza e
   stato), `get_file` (le parole di PDF e testi), `list_calls`, `create_poll`, `vote_poll`, `send_trillo`,
   `answer_meeting`. Gli eventi: `new_message`, `user_sent`, `reaction_changed`, `proposal_resolved`,
   `free_writing_changed`.
5. **Cerca** nell'archivio locale (SQLite) e poi controlla le parole sul testo leggibile, come inizio di parola;
   `from:nome` filtra per persona.

**Cosa di RustyTeams non c'è, perché Trillo non ce l'ha:** `user_typing` (Trillo non manda "sta scrivendo"),
`get_transcript` (le chiamate non si trascrivono), `list_channels` (Trillo ha gruppi, non canali: sono in
`list_chats`), `schedule_wakeup` (in RustyTeams serve solo alle sessioni di agenti che l'app stessa avvia).

**Limiti.** Il permesso di scrivere da solo vale per la chat e per tutti gli agenti collegati, non per uno solo.
`find_availability` conosce solo le riunioni delle chat in cui è l'utente. Funziona solo con l'app aperta, e solo
sul PC: il telefono non ha il server. Il codice segreto è salvato in `impostazioni.toml`, leggibile solo
dall'utente, come il codice del team.
