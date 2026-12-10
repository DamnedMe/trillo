# ADR 009 · Installer fatto in casa con Slint

**Stato:** accettata (dicembre 2026)

**Contesto.** Serve un installer curato e uguale su Windows 11 e su CachyOS, che non chieda permessi di
amministratore e che sappia aggiornare e disinstallare. Il repository è privato, quindi un pacchetto AUR
non potrebbe scaricare i sorgenti.

**Decisione.** `apps/trillo-installer` (binario `trillo-setup`) è una finestra Slint a quattro passi che
contiene l'app compressa: la CI compila `trillo`, poi l'installer con `TRILLO_PAYLOAD` che punta all'app.
L'installazione è per utente:

- Windows: `%LOCALAPPDATA%\Programs\Trillo`, scorciatoia nel menu Start con l'AppUserModelID `Trillo.Trillo`
  (raggruppa la finestra nella barra e dà il nome alle notifiche), avvio automatico in `HKCU\…\Run`,
  voce in "App installate" che avvia `trillo-setup.exe --uninstall`.
- Linux: `~/.local/lib/trillo`, link in `~/.local/bin`, voce nel menu (`trillo.desktop`, con l'azione
  "Disinstalla"), icone hicolor, avvio automatico in `~/.config/autostart`. La finestra si presenta come
  `trillo`, così KDE e GNOME la legano alla voce del menu.

Con l'avvio automatico l'app parte ridotta a icona (`--minimized`). La disinstallazione toglie solo i file
che l'installer ha messo e, se richiesto, chat e impostazioni.

**Alternative.** MSI o NSIS su Windows e un pacchetto AUR su Linux: due strumenti diversi, due aspetti
diversi, e su Windows i permessi di amministratore. Un AUR resta possibile se il repository diventa pubblico.

**Conseguenze.** L'eseguibile non è firmato: al primo avvio Windows SmartScreen mostra "PC protetto da
Windows" e bisogna scegliere "Ulteriori informazioni" e poi "Esegui comunque". Una firma del codice
eliminerebbe l'avviso ma costa ogni anno. Gli aggiornamenti si fanno riavviando un installer più nuovo.
