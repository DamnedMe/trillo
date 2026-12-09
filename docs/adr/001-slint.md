# ADR 001 · Interfaccia con Slint

**Stato:** accettata (dicembre 2026)

**Contesto.** L'app deve essere leggera, reattiva e uguale su Windows 11 e Linux. Il team scrive in Rust.

**Decisione.** Interfaccia in Slint (file `.slint` + Rust). Rendering nativo, senza webview.
L'effetto vetro si ottiene con isole traslucide sopra uno sfondo già sfocato, perché Slint non ha il backdrop blur.

**Alternative.** Tauri (webview): più flessibile per la grafica, ma usa più RAM e dipende da WebView2 e WebKitGTK.
egui/iced: meno adatti a un'interfaccia curata come quella disegnata.

**Conseguenze.** Il prototipo della videochiamata è la prova. Se il risultato grafico non convince si passa a Tauri:
i crate `trillo-core`, `trillo-media` e `trillo-crypto` restano gli stessi.
