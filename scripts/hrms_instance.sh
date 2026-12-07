#!/usr/bin/env bash
# Builds the throwaway instance the HRMS checks run against: the e2e instance of aether/tests/e2e/api_tokens plus the base and
# HRMS plugins, an HR manager (`owner`) and an ordinary member (`bob`). Uses its own in-memory SurrealDB on DB_PORT (default
# 18555, refused if something already listens there) and serves on 127.0.0.1:17890 (refused likewise).
#   scripts/hrms_instance.sh up      # start everything (REPO=enterprise uses the enterprise tree)
#   scripts/hrms_instance.sh down    # stop what `up` started
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
repo="${REPO:-aether}"; e2e="$root/$repo/tests/e2e/api_tokens"; bin="$root/$repo/target/debug/aether"
plugins="$root/plugins/borjestech"; db_port="${DB_PORT:-18555}"; log="${TMPDIR:-/tmp}/hrms_instance"
mkdir -p "$log"
pid_on() { ss -ltnp | grep ":$1 " | sed -n 's/.*pid=\([0-9]*\).*/\1/p' | head -1; }
a() { "$bin" -c "$e2e/aether.toml" "$@"; }
case "${1:-}" in
down)
  for port in 17890 "$db_port"; do pid="$(pid_on "$port")"; [ -n "$pid" ] && kill "$pid"; done; exit 0 ;;
up)
  for port in 17890 "$db_port"; do [ -z "$(pid_on "$port")" ] || { echo "port $port is in use; not touching it" >&2; exit 1; }; done
  setsid -f surreal start memory --user root --pass root --bind "127.0.0.1:$db_port" >"$log/surreal.log" 2>&1 </dev/null
  until ss -ltn | grep -q ":$db_port "; do sleep 1; done
  rm -rf "$e2e/app_dir"; DB_PORT="$db_port" "$e2e/setup.sh" >/dev/null
  a --load-plugins "$plugins/base" >/dev/null; a --load-plugins "$plugins/hrms" >/dev/null
  for p in company country party currency calendar hr hr_compensation hr_config hr_leave hr_expense hr_attendance hr_documents hr_payroll; do a --install-plugin "$p" --org tok_org >/dev/null; done
  for r in org_admin hr.hr_manager hr.hr_user hr_leave.leave_admin; do a --grant-role "$r" --username owner --org tok_org >/dev/null; done
  (cd "$e2e" && setsid -f ./serve.sh >"$log/serve.log" 2>&1 </dev/null)
  for _ in $(seq 1 90); do curl -s -m2 -o /dev/null http://127.0.0.1:17890/api/nexus/v1/discovery && break; sleep 1; done
  echo "up: http://127.0.0.1:17890 (owner/bob, password Test-pass-123)" ;;
*) echo "usage: $0 up|down" >&2; exit 2 ;;
esac
