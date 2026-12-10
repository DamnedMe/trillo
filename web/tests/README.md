# Prove della web app

Le prove aprono la web app in Chromium così come la serve il server di Trillo.

```sh
# 1. la web app
cd web && npm ci && npm run build
# 2. il server locale (in un altro terminale; serve un file .dev.vars, vedi deploy/cloudflare.md)
cd apps/trillo-worker && npx wrangler@4 dev --port 8787
# 3. le prove
cd web && TRILLO_TEST_SECRET=<codice del team di prova> npm test
```

- `diagnosis.spec.ts`: la pagina "Verifica del telefono" passa tutti i controlli e l'archivio resta dopo aver ricaricato.
- `chat.spec.ts`: un browser si registra e scambia messaggi cifrati con un "computer" vero
  (`crates/trillo-core/examples/peer.rs`). Senza `TRILLO_TEST_SECRET` viene saltata.
- `link.spec.ts`: un browser si collega, con il codice del QR, all'account di quel "computer" e scrive come la
  stessa persona (ADR 014). Senza `TRILLO_TEST_SECRET` viene saltata.

`TRILLO_CHROMIUM` indica un Chromium già installato, se non si vuole scaricare quello di Playwright
(`npx playwright install chromium`).

`npx playwright test --project=webkit diagnosis` ripete la verifica nel WebKit di Playwright: non è il Safari
di un iPhone, ma è il parente più vicino che gira su Linux. La CI la esegue senza bloccare la pubblicazione.
