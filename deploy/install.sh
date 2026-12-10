#!/usr/bin/env bash
# Installs Trillo's server on Ubuntu (Oracle Cloud, any VPS).
#   ./install.sh trillo.example.it   with a domain pointing to this server (HTTPS)
#   ./install.sh                     without a domain: plain HTTP, only for tests
#
# Calls through LiveKit Cloud instead of a LiveKit on this server (for small VMs):
#   LIVEKIT_CLOUD_URL=wss://xxx.livekit.cloud LIVEKIT_CLOUD_KEY=... LIVEKIT_CLOUD_SECRET=... ./install.sh dominio
set -euo pipefail
cd "$(dirname "$0")"

DOMAIN="${1:-}"

if ! command -v docker >/dev/null; then
  echo "== Installo Docker"
  curl -fsSL https://get.docker.com | sudo sh
fi

# Small VMs (1 GB, e.g. Oracle's free AMD one) need swap to compile trillo-server.
MEM_KB="$(awk '/MemTotal/ {print $2}' /proc/meminfo)"
if [ "$MEM_KB" -lt 2500000 ] && [ "$(swapon --show | wc -l)" -eq 0 ]; then
  echo "== Poca RAM: aggiungo 2 GB di swap"
  sudo fallocate -l 2G /swapfile
  sudo chmod 600 /swapfile
  sudo mkswap /swapfile >/dev/null
  sudo swapon /swapfile
  echo '/swapfile none swap sw 0 0' | sudo tee -a /etc/fstab >/dev/null
fi

echo "== Apro le porte nel firewall del sistema"
# Oracle's Ubuntu images reject everything except SSH with iptables rules.
open_port() {
  sudo iptables -C INPUT -p "$1" --dport "$2" -j ACCEPT 2>/dev/null ||
    sudo iptables -I INPUT -p "$1" --dport "$2" -j ACCEPT
}
open_port tcp 80
open_port tcp 443
open_port tcp 7881
open_port udp 50000:60000
if command -v netfilter-persistent >/dev/null; then sudo netfilter-persistent save; fi

if [ ! -f .env ]; then
  echo "== Genero chiavi e codice del team"
  rand() { head -c 32 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c "$1"; }
  IP="$(curl -fsS https://api.ipify.org || hostname -I | cut -d' ' -f1)"
  if [ -n "$DOMAIN" ]; then
    SITE="$DOMAIN"; PUBLIC="https://$DOMAIN"; WS="wss://$DOMAIN"
  else
    SITE="http://"; PUBLIC="http://$IP"; WS="ws://$IP"
  fi
  if [ -n "${LIVEKIT_CLOUD_URL:-}" ]; then
    # Calls on LiveKit Cloud: no LiveKit container here.
    PROFILES=""; WS="$LIVEKIT_CLOUD_URL"
    KEY="${LIVEKIT_CLOUD_KEY:?manca LIVEKIT_CLOUD_KEY}"
    SECRET="${LIVEKIT_CLOUD_SECRET:?manca LIVEKIT_CLOUD_SECRET}"
  else
    PROFILES="livekit"; KEY="trillo$(rand 8)"; SECRET="$(rand 40)"
  fi
  cat > .env <<ENV
COMPOSE_PROFILES=$PROFILES
TRILLO_SITE=$SITE
TRILLO_PUBLIC_URL=$PUBLIC
LIVEKIT_PUBLIC_URL=$WS
TRILLO_TEAM_SECRET=$(rand 24)
LIVEKIT_API_KEY=$KEY
LIVEKIT_API_SECRET=$SECRET
ENV
  chmod 600 .env
fi

echo "== Avvio (la prima volta compila trillo-server: qualche minuto)"
sudo docker compose up -d --build

set -a; . ./.env; set +a
cat <<MSG

Fatto. Su ogni PC del team:

  trillo --server $TRILLO_PUBLIC_URL --secret $TRILLO_TEAM_SECRET --room team --name "Nome Cognome" --key "frase segreta"

Controllo:  curl $TRILLO_PUBLIC_URL/health
Log:        sudo docker compose logs -f
MSG
