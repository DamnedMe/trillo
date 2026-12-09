# ADR 007 · Traduzione sul dispositivo (Bergamot)

**Stato:** proposta (dicembre 2026)

**Contesto.** La traduzione dei messaggi deve essere gratuita e non rompere la cifratura end-to-end.

**Decisione.** Traduzione locale con i modelli Bergamot (gli stessi di Firefox Translations), scaricati su richiesta
per ogni coppia di lingue. Il testo non lascia mai il PC.

**Alternative.** API esterne (DeepL, Google): costano oltre una soglia e il testo uscirebbe dal dispositivo in chiaro.

**Conseguenze.** Circa 15–40 MB per coppia di lingue, scaricati solo se servono. Da verificare il binding Rust nella fase 5.
