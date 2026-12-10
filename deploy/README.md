# Server di Trillo su una VM propria

> La strada consigliata è [Cloudflare + LiveKit Cloud](cloudflare.md), senza macchine da gestire.
> Questo kit serve se volete ospitare tutto su un vostro server.

Un solo server Linux con IP pubblico (per esempio la VM gratuita di Oracle Cloud) ospita:

- **LiveKit**, che smista audio e video delle chiamate;
- **trillo-server**, che controlla il codice del team e rilascia i permessi per le chiamate;
- **Caddy**, che mette HTTPS davanti a entrambi e rinnova da solo il certificato.

## 1. La VM (Oracle Cloud)

1. Crea un'istanza **Ubuntu 24.04**, forma **VM.Standard.A1.Flex** (Ampere, Always Free): 2 OCPU e 12 GB bastano e avanzano.
2. Nella *Virtual Cloud Network* dell'istanza, sotto *Security List*, aggiungi le regole in ingresso da `0.0.0.0/0`:

   | Protocollo | Porte | A cosa serve |
   |---|---|---|
   | TCP | 80, 443 | HTTPS e certificato |
   | TCP | 7881 | Chiamate su TCP (reti che bloccano UDP) |
   | UDP | 50000-60000 | Audio e video |

3. Serve un nome che punti all'IP pubblico della VM: un sottodominio gratuito di [DuckDNS](https://www.duckdns.org) (es. `trillo-team.duckdns.org`) oppure un record **A** di un tuo dominio.

## 2. Installazione

Collegati alla VM con SSH e lancia:

```sh
git clone https://github.com/DamnedMe/trillo.git
cd trillo/deploy
./install.sh trillo.tuodominio.it    # con dominio (HTTPS)
./install.sh                         # senza dominio: solo per prove, in chiaro
```

Il repository è privato: per clonarlo serve un [token di accesso](https://github.com/settings/tokens) in sola lettura,
oppure copia la cartella con `scp`.

Lo script installa Docker, apre le porte nel firewall di Ubuntu, genera chiavi e codice del team in `deploy/.env`
e avvia tutto. Alla fine stampa il comando da dare a ogni PC del team.

Senza dominio l'audio e il video restano cifrati end-to-end (`--key`), ma il codice del team viaggia senza HTTPS.

## Variante: chiamate su LiveKit Cloud

Su una VM piccola (es. la AMD gratuita di Oracle, 1 GB) LiveKit non ci sta: le chiamate passano da
[LiveKit Cloud](https://livekit.io) (piano gratuito: 5.000 minuti al mese) e sulla VM gira solo `trillo-server`.
Crea un progetto su LiveKit Cloud, copia URL, API key e secret, poi:

```sh
LIVEKIT_CLOUD_URL=wss://tuo-progetto.livekit.cloud \
LIVEKIT_CLOUD_KEY=APIxxxx LIVEKIT_CLOUD_SECRET=xxxx \
./install.sh trillo-team.duckdns.org
```

Lo script aggiunge da solo 2 GB di swap se la RAM è poca. La prima compilazione su una VM così richiede 15-30 minuti.

## Comandi utili

```sh
sudo docker compose ps               # stato dei servizi
sudo docker compose logs -f          # log in tempo reale
git pull && sudo docker compose up -d --build   # aggiornamento
```

Le chiavi sono in `deploy/.env`: non va mai caricato su GitHub (è già in `.gitignore`).
