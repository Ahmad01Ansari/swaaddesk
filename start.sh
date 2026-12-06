#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUN_DIR="$ROOT_DIR/data/run"
MARIADB_DIR="${MARIADB_DIR:-/var/tmp/pos-mariadb}"
MARIADB_PORT="${MARIADB_PORT:-3307}"
MARIADB_SOCK="${MARIADB_SOCK:-/tmp/pos-mariadb.sock}"
APP_PORT="${PORT:-8090}"

mkdir -p "$RUN_DIR" "$ROOT_DIR/data"

if [ -f "$ROOT_DIR/.env" ]; then
  set -a
  # shellcheck disable=SC1091
  source "$ROOT_DIR/.env"
  set +a
fi

export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

# 1. Ensure binaries & frontend bundle exist
if [ ! -x "$ROOT_DIR/server/target/debug/pos-server" ] && [ ! -x "$ROOT_DIR/server/target/release/pos-server" ]; then
  echo "[start] Building pos-server (first-time setup)..."
  (cd "$ROOT_DIR/server" && cargo build --bin pos-server)
fi
SERVER_BIN="$ROOT_DIR/server/target/debug/pos-server"
if [ -x "$ROOT_DIR/server/target/release/pos-server" ]; then
  SERVER_BIN="$ROOT_DIR/server/target/release/pos-server"
fi

if [ ! -d "$ROOT_DIR/web/dist" ]; then
  echo "[start] Building web frontend (first-time setup)..."
  (cd "$ROOT_DIR/web" && npm install --no-audit --no-fund && npm run build)
fi

if ! command -v cloudflared >/dev/null 2>&1; then
  echo "[start] Installing cloudflared into $HOME/.local/bin..."
  mkdir -p "$HOME/.local/bin"
  curl -fsSL https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64 -o "$HOME/.local/bin/cloudflared"
  chmod +x "$HOME/.local/bin/cloudflared"
fi

# 2. Start MariaDB if not already running on $MARIADB_PORT
if mariadb --socket="$MARIADB_SOCK" -u root -e "SELECT 1" >/dev/null 2>&1; then
  echo "[start] MariaDB already running on port $MARIADB_PORT."
else
  if [ ! -d "$MARIADB_DIR/mysql" ]; then
    echo "[start] Initializing MariaDB data directory at $MARIADB_DIR..."
    mkdir -p "$MARIADB_DIR"
    mariadb-install-db --datadir="$MARIADB_DIR" --auth-root-authentication-method=normal >/dev/null 2>&1
  fi
  echo "[start] Starting MariaDB on 127.0.0.1:$MARIADB_PORT..."
  nohup /usr/sbin/mariadbd --no-defaults \
    --datadir="$MARIADB_DIR" \
    --port="$MARIADB_PORT" \
    --socket="$MARIADB_SOCK" \
    --pid-file="/tmp/pos-mariadb.pid" \
    --bind-address=127.0.0.1 \
    --character-set-server=utf8mb4 \
    --collation-server=utf8mb4_unicode_ci \
    --max-allowed-packet=256M \
    >"$RUN_DIR/mariadb.log" 2>&1 &
  echo $! > "$RUN_DIR/mariadb.pid"

  for _ in $(seq 1 30); do
    if mariadb --socket="$MARIADB_SOCK" -u root -e "SELECT 1" >/dev/null 2>&1; then
      break
    fi
    sleep 0.5
  done

  mariadb --socket="$MARIADB_SOCK" -u root -e \
    "CREATE USER IF NOT EXISTS 'pos'@'%' IDENTIFIED BY 'pos';
     CREATE USER IF NOT EXISTS 'pos'@'localhost' IDENTIFIED BY 'pos';
     CREATE USER IF NOT EXISTS 'pos'@'127.0.0.1' IDENTIFIED BY 'pos';
     GRANT ALL PRIVILEGES ON *.* TO 'pos'@'%' WITH GRANT OPTION;
     GRANT ALL PRIVILEGES ON *.* TO 'pos'@'localhost' WITH GRANT OPTION;
     GRANT ALL PRIVILEGES ON *.* TO 'pos'@'127.0.0.1' WITH GRANT OPTION;
     CREATE DATABASE IF NOT EXISTS pos_master;
     FLUSH PRIVILEGES;"
fi

# 3. Start pos-server if not already listening
if curl -fsS "http://127.0.0.1:$APP_PORT/api/health" >/dev/null 2>&1; then
  echo "[start] SwaadDesk server already running on port $APP_PORT."
else
  echo "[start] Starting SwaadDesk server on port $APP_PORT..."
  nohup env \
    SAAS_MODE="${SAAS_MODE:-true}" \
    MASTER_DATABASE_URL="${MASTER_DATABASE_URL:-mysql://pos:pos@127.0.0.1:$MARIADB_PORT/pos_master}" \
    PROVISION_DATABASE_URL="${PROVISION_DATABASE_URL:-mysql://pos:pos@127.0.0.1:$MARIADB_PORT/pos_master}" \
    BASE_DOMAIN="${BASE_DOMAIN:-localhost}" \
    SUPER_ADMIN_DOMAIN="${SUPER_ADMIN_DOMAIN:-admin.localhost}" \
    SUPER_ADMIN_EMAIL="${SUPER_ADMIN_EMAIL:-superadmin@example.com}" \
    SUPER_ADMIN_PASSWORD="${SUPER_ADMIN_PASSWORD:-superadmin123}" \
    DATA_DIR="$ROOT_DIR/data" \
    WEB_DIR="$ROOT_DIR/web/dist" \
    PORT="$APP_PORT" \
    TRUSTED_PROXIES="${TRUSTED_PROXIES:-1}" \
    "$SERVER_BIN" >"$RUN_DIR/pos-server.log" 2>&1 &
  echo $! > "$RUN_DIR/pos-server.pid"

  for _ in $(seq 1 30); do
    if curl -fsS "http://127.0.0.1:$APP_PORT/api/health" >/dev/null 2>&1; then
      break
    fi
    sleep 0.5
  done
fi

# 4. Start Cloudflare Tunnel
if [ -f "$RUN_DIR/cloudflared.pid" ] && kill -0 "$(cat "$RUN_DIR/cloudflared.pid")" 2>/dev/null; then
  echo "[start] Cloudflare tunnel already running."
else
  : > "$RUN_DIR/cloudflared.log"
  if [ -n "${CF_TUNNEL_TOKEN:-}" ]; then
    echo "[start] Starting named Cloudflare Tunnel (using CF_TUNNEL_TOKEN)..."
    nohup cloudflared tunnel --no-autoupdate run --token "$CF_TUNNEL_TOKEN" >"$RUN_DIR/cloudflared.log" 2>&1 &
    echo $! > "$RUN_DIR/cloudflared.pid"
  else
    echo "[start] Starting Cloudflare Quick Tunnel -> http://127.0.0.1:$APP_PORT..."
    nohup cloudflared tunnel --no-autoupdate --url "http://127.0.0.1:$APP_PORT" >"$RUN_DIR/cloudflared.log" 2>&1 &
    echo $! > "$RUN_DIR/cloudflared.pid"
    TUNNEL_URL=""
    for _ in $(seq 1 30); do
      TUNNEL_URL="$(grep -oE 'https://[a-zA-Z0-9.-]+\.trycloudflare\.com' "$RUN_DIR/cloudflared.log" | head -n 1 || true)"
      if [ -n "$TUNNEL_URL" ]; then
        break
      fi
      sleep 0.5
    done
  fi
fi

echo ""
echo "============================================================"
echo " SwaadDesk (Powered by Fayvion AI) is running!"
echo "============================================================"
echo " Local Super Admin : http://${SUPER_ADMIN_DOMAIN:-admin.localhost}:$APP_PORT"
echo " Local Demo Tenant : http://restaurant-demo.${BASE_DOMAIN:-localhost}:$APP_PORT"
if [ -n "${TUNNEL_URL:-}" ]; then
  echo " Public Tunnel URL : $TUNNEL_URL"
  echo " Public Demo Admin : $TUNNEL_URL/auth/login?tenant=restaurant-demo"
  echo " Public Table 3 QR : $TUNNEL_URL/dm?t=3&tenant=restaurant-demo"
elif [ -n "${CF_TUNNEL_TOKEN:-}" ]; then
  echo " Named Tunnel      : Running with CF_TUNNEL_TOKEN (check $RUN_DIR/cloudflared.log)"
else
  echo " Public Tunnel     : Initializing... check $RUN_DIR/cloudflared.log"
fi
echo " Logs              : $RUN_DIR/{mariadb,pos-server,cloudflared}.log"
echo " Stop all services : ./stop.sh"
echo "============================================================"
