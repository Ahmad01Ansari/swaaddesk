#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUN_DIR="$ROOT_DIR/data/run"

stop_pid_file() {
  local name="$1"
  local file="$RUN_DIR/$name.pid"
  if [ -f "$file" ]; then
    local pid
    pid="$(cat "$file" 2>/dev/null || true)"
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
      echo "[stop] Stopping $name (PID $pid)..."
      kill "$pid" 2>/dev/null || true
      for _ in $(seq 1 15); do
        if ! kill -0 "$pid" 2>/dev/null; then
          break
        fi
        sleep 0.3
      done
      if kill -0 "$pid" 2>/dev/null; then
        kill -9 "$pid" 2>/dev/null || true
      fi
    fi
    rm -f "$file"
  fi
}

stop_pid_file "cloudflared"
stop_pid_file "pos-server"
stop_pid_file "mariadb"

# Clean up any matching processes started outside start.sh
pkill -f "cloudflared tunnel" 2>/dev/null || true
pkill -f "$ROOT_DIR/server/target/.*/pos-server" 2>/dev/null || true
pkill -f "mariadbd.*--port=${MARIADB_PORT:-3307}" 2>/dev/null || true

echo "[stop] All SwaadDesk services (Cloudflare Tunnel, pos-server, MariaDB) stopped."
