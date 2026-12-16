# ADR 021 — Ricevere messaggi con la finestra chiusa

**Stato:** accettato (2026-12-16). Provato qui su Linux (Xvfb, server locale, un collega finto che scrive,
un pannello di sistema finto per l'icona e le notifiche). **Non provato** su Windows: le parti solo Windows
(registro, notifiche cliccabili, memoria restituita, angoli della finestra ricreata) sono controllate dal
compilatore ma non sono mai state viste girare.

**Contesto.** Chiudere la finestra con la X chiudeva Trillo: fino alla riapertura non arrivavano messaggi,
trilli né chiamate. Damian ha chiesto di riceverli anche "con Trillo chiuso", facendo molta attenzione al
consumo di risorse del PC.

**Decisione.**

1. **Lo stesso Trillo resta acceso, senza finestra.** Con la X la finestra viene distrutta davvero (non solo
   nascosta: `SLINT_DESTROY_WINDOW_ON_HIDE`, come Slint fa sempre su Wayland), quindi niente superficie di
   disegno e niente ridisegni. Restano il motore e la connessione al server che c'erano già. Due secondi
   dopo Trillo restituisce al sistema la memoria che non usa più (`malloc_trim` su Linux, il working set su
   Windows). Riaprendo, la finestra si ricrea dove era. Anche il server per gli agenti (ADR 020) resta
   acceso, e una sua proposta arriva come notifica.
2. **Un'icona vicino all'orologio** (`ui/tray.slint`, l'elemento `SystemTrayIcon` di Slint 1.19: nessuna
   dipendenza in più). Un clic la riapre; il menu ha "Apri Trillo" ed "Esci da Trillo". Un pallino rosso e il
   testo al passaggio del mouse dicono quante chat aspettano di essere lette (non conta quelle silenziate,
   tranne per i trilli). La prima volta che si chiude, una notifica spiega che Trillo resta attivo.
3. **Con la finestra chiusa niente risulta letto.** Prima le chat aperte nei pannelli venivano segnate come
   lette appena arrivava qualcosa, anche con la finestra ridotta a icona. Con la finestra chiusa no: si
   segnano quando la finestra torna. Il motore smette anche di ricaricare i messaggi delle chat aperte a ogni
   novità; li ricarica alla riapertura.
4. **Un solo Trillo alla volta.** Il primo tiene un blocco su `trillo.lock` nella cartella dei dati e ascolta
   su una porta locale (`trillo.porta`); un secondo avvio (menu Start, icona sul desktop) gli chiede la
   finestra ed esce. Senza, due copie lavorerebbero sulle stesse chiavi di cifratura.
5. **Avvio con il computer:** `--minimized` ora parte direttamente nell'icona, senza mai creare la finestra.
   In Impostazioni la nuova voce "Avvio e chiusura" ha due interruttori: "Resta attivo vicino all'orologio"
   (acceso di serie) e "Avvia con il computer", che scrive la stessa voce dell'installatore (chiave `Run` su
   Windows, `~/.config/autostart` su Linux); l'installatore la rispetta quando aggiorna.
6. **Notifiche cliccabili anche su Windows.** Prima il clic su un avviso di Windows non faceva niente; ora
   riapre la finestra sulla chat (finché l'avviso è sullo schermo).

**Scartato: un programmino separato.** La connessione col server dice solo "c'è qualcosa di nuovo": per
sapere chi scrive e cosa, bisogna scaricare e decifrare, cioè avere tutta la cifratura (MLS) e l'archivio
di Trillo. Un secondo programma peserebbe quasi come Trillo senza finestra, e due programmi sulle stesse
chiavi rischiano di rovinarle.

**Limiti.** Su Linux l'icona usa lo standard StatusNotifierItem: KDE Plasma (CachyOS) la mostra; GNOME
solo con l'estensione AppIndicator. Senza pannello Trillo resta comunque attivo e si riapre dalle notifiche o
avviandolo di nuovo. Su Windows 11 un'icona nuova finisce tra quelle nascoste (la freccia ^) finché non la si
trascina accanto all'orologio. Un aggiornamento scaricato si installa ancora alla prossima apertura di
Trillo o con "Installa e riavvia": se Trillo resta acceso per giorni, ci vuole quel clic.
