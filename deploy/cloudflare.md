# Server su Cloudflare + chiamate su LiveKit Cloud

È il modo consigliato per far girare Trillo (vedi ADR 006). Non c'è nessuna
macchina da gestire e i piani gratuiti bastano per un team di 5 persone.

| Pezzo | Dove gira | Cosa fa | Piano gratuito |
|---|---|---|---|
| `apps/trillo-worker` | Cloudflare Workers | Controlla il codice del team e rilascia i token di chiamata. Dalla fase 3 anche chat (Durable Objects) e file (R2) | 100.000 richieste al giorno |
| Chiamate | LiveKit Cloud | Smista audio, video e schermo tra i partecipanti, già cifrati dai client | 5.000 minuti-partecipante e 50 GB in uscita al mese, poi si ferma (nessun addebito) |

L'interfaccia resta la nostra: LiveKit Cloud è solo il "centralino", non apre
pagine web e non vede i contenuti delle chiamate (cifratura end-to-end).

## 1. LiveKit Cloud

1. Crea un account su <https://cloud.livekit.io> (piano **Build**, gratuito).
2. Crea un progetto, per esempio `trillo`.
3. In **Settings → API Keys** crea una chiave. Annota tre valori:
   - **URL** del progetto, tipo `wss://trillo-abc123.livekit.cloud`
   - **API Key**, tipo `APIxxxxxxxx`
   - **API Secret** (si vede solo una volta)

## 2. Cloudflare

1. Crea un account su <https://dash.cloudflare.com/sign-up> (piano Free).
2. Apri **Workers & Pages** una volta: Cloudflare ti fa scegliere il
   sottodominio `*.workers.dev` (per esempio `trillo-team`). Il server sarà
   `https://trillo.trillo-team.workers.dev`.
3. Copia l'**Account ID** (pagina iniziale dell'account, colonna a destra,
   oppure menu dell'account → *Copy account ID*).
4. Vai su **Manage account → Account API tokens → Create Token** e usa il
   modello **Edit Cloudflare Workers**. Limita il token al tuo account e copia
   il valore.

## 3. GitHub (una volta sola)

Nel repository: **Settings → Secrets and variables → Actions**.

Scheda **Secrets** (*New repository secret*):

| Nome | Valore |
|---|---|
| `CLOUDFLARE_API_TOKEN` | token del punto 2.4 |
| `CLOUDFLARE_ACCOUNT_ID` | Account ID del punto 2.3 |
| `LIVEKIT_API_KEY` | API Key di LiveKit |
| `LIVEKIT_API_SECRET` | API Secret di LiveKit |
| `TRILLO_TEAM_SECRET` | un codice lungo a scelta, da dare ai colleghi |
| `TRILLO_UPDATE_SECRET` | una frase lunga a scelta (almeno 20 caratteri), da non dare a nessuno: firma gli aggiornamenti automatici e, con una chiave ricavata a parte, l'APK per Android ([ADR 016](../docs/adr/016-android.md)) ([ADR 010](../docs/adr/010-aggiornamenti.md)) |

Scheda **Variables** (*New repository variable*):

| Nome | Valore |
|---|---|
| `LIVEKIT_URL` | URL del progetto LiveKit (`wss://…livekit.cloud`) |

Poi **Actions → CI → Run workflow** su `main`. Il job *Server su Cloudflare*
compila il Worker e lo pubblica; i segreti vengono copiati su Cloudflare a ogni
pubblicazione, quindi per cambiarli basta aggiornarli su GitHub e rilanciare.

Verifica: aprendo `https://trillo.<sottodominio>.workers.dev/health` deve
comparire `ok`.

## 4. Sui PC del team

Al primo avvio Trillo chiede tre dati e li salva nel profilo dell'utente:

| Campo | Cosa scrivere |
|---|---|
| Il tuo nome | come ti vedono gli altri |
| Indirizzo del server | `trillo.<sottodominio>.workers.dev` (`https://` si aggiunge da solo) |
| Codice del team | il valore di `TRILLO_TEAM_SECRET` |

"Entra" controlla subito server e codice, poi salva. Dai successivi avvii Trillo
si apre direttamente sulle chat. La chiave che cifra le chiamate non si scrive
più: i dispositivi del team se la scambiano da soli (MLS). Per cambiare i dati:
`trillo --setup`.

Le impostazioni stanno in `%APPDATA%\Trillo\impostazioni.toml` (Windows) o
`~/.config/trillo/impostazioni.toml` (Linux).

## 5. Sul telefono (in costruzione)

Lo stesso indirizzo del server, aperto nel browser del telefono
(`https://trillo.<sottodominio>.workers.dev`), mostra la web app: per ora le
chat di testo, il trillo, lo stato e i dispositivi. Aggiungendo `/?verifica`
all'indirizzo si apre la pagina "Verifica del telefono", che controlla se quel
telefono può far girare Trillo: vedi [ADR 013](../docs/adr/013-telefono.md).
La CI compila la web app e la pubblica insieme al server.

## Quanto dura il piano gratuito

- **Solo audio**: circa 16 ore al mese di chiamate a 5 (limite dei minuti).
- **Video**: il limite vero sono i 50 GB in uscita. In griglia a 5 si va da
  circa 4 GB/ora (video piccoli) a 13 GB/ora (video grandi), quindi da 4 a 12
  ore al mese. Lo schermo condiviso pesa poco.
- Superato il limite, le nuove chiamate falliscono fino al mese successivo:
  nessun addebito. La dashboard di LiveKit mostra il consumo.

### L'avviso prima del limite

Il piano gratuito di LiveKit non permette di leggere il consumo dalla sua API
(risponde "scale plan or higher is required"). Per questo le app di Trillo
contano da sole i dati che ricevono in chiamata (è quello che LiveKit fattura
come traffico) e ogni mezzo minuto lo dicono al server, che tiene il totale
del mese (`GET /api/v1/usage` con il codice del team).

Ogni mattina l'azione **Consumo dei piani gratuiti**
(`.github/workflows/consumo.yml`) legge il totale e, oltre una soglia, apre
una issue assegnata al proprietario del repository (una al mese):

| Cosa | Limite gratuito | Avviso a |
|---|---|---|
| Traffico chiamate (LiveKit) | 50 GB | 45 GB |
| Minuti in chiamata (LiveKit) | 5.000 | 4.500 |
| Archivio del server (Cloudflare) | 1 GB per oggetto | 0,8 GB |

Il conteggio parte con le app che hanno questa funzione: le chiamate fatte
prima, o da app non aggiornate, non vengono contate. È una stima fatta dai
dispositivi, quindi può scostarsi di poco dal numero di LiveKit: la dashboard
di LiveKit resta il dato ufficiale. Si può lanciare il controllo a mano da
Actions → Consumo dei piani gratuiti → Run workflow.

Se non basta, il passo successivo è Cloudflare Realtime (1.000 GB al mese
gratis), che però richiede di riscrivere la parte WebRTC del client.

## Pubblicare a mano (facoltativo)

Serve Node.js e Rust con il target `wasm32-unknown-unknown`:

```
cd apps/trillo-worker
npx wrangler login
npx wrangler secret put TRILLO_TEAM_SECRET   # e così per LIVEKIT_API_KEY, LIVEKIT_API_SECRET
npx wrangler deploy --var LIVEKIT_URL:wss://trillo-abc123.livekit.cloud
```

Per provarlo in locale: crea `apps/trillo-worker/.dev.vars` con i tre segreti
(non va su git) e lancia `npx wrangler dev`.
