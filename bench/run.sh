#!/usr/bin/env bash
# Compares PostgreSQL reached directly with PostgreSQL reached through QueryTap: the bare
# proxy (bench_proxy) or querytapd with its store and live event stream clients.
# See bench/README.md. Needs pgbench, psql and a Postgres with the bench role and databases.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PGHOST_=${PGHOST_:-127.0.0.1}
PGPORT_=${PGPORT_:-5432}
PROXY_PORT=${PROXY_PORT:-6543}
DUR=${DUR:-10}
THREADS=${THREADS:-2}
GROUPS_=${GROUPS_:-"concurrency rate variants dbsize large"}
API_PORT=${API_PORT:-7420}
EVENT_CLIENTS=${EVENT_CLIENTS:-5}
SLOW_MS=${SLOW_MS:-50}
LAG_WAIT=${LAG_WAIT:-30}
RATE_DUR=${RATE_DUR:-60}
SOAK=${SOAK:-600}
WARMUP=${WARMUP:-60}
REPEAT=${REPEAT:-3}
OUT=${OUT:-$ROOT/bench/out}
export PGUSER=${PGUSER:-bench} PGPASSWORD=${PGPASSWORD:-bench}
BIN=$ROOT/target/release/examples/bench_proxy
SERVER=$ROOT/target/release/querytapd
# querytapd built with the bench-plain-store feature: the same code, the store not encrypted.
SERVER_PLAIN=$ROOT/target/bench-plain/release/querytapd
CLIENTS=$ROOT/target/release/examples/bench_clients
mkdir -p "$OUT"
RESULTS=$OUT/results.md
TMP=$(mktemp -d)
cleanup() {
  [ -n "${CLIENTS_PID:-}" ] && kill "$CLIENTS_PID" 2>/dev/null
  [ -n "${PROXY_PID:-}" ] && kill "$PROXY_PID" 2>/dev/null
  rm -rf "$TMP"
}
trap cleanup EXIT

echo "| group | workload | db | clients | variant | tps | avg ms | p50 ms | p95 ms | p99 ms | proxy cpu % | proxy peak MB | dropped | lagged fast/server | rss growth MB |" > "$RESULTS"
echo "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|" >> "$RESULTS"

[ -x "$BIN" ] || cargo build --release -p querytap-proxy --example bench_proxy --manifest-path "$ROOT/Cargo.toml"
if [[ "$GROUPS_" =~ server|churn|slow|soak|compare ]]; then
  [ -x "$SERVER" ] && [ -x "$CLIENTS" ] || cargo build --release -p querytap-server --bin querytapd --example bench_clients --manifest-path "$ROOT/Cargo.toml"
fi
if [[ "$GROUPS_" =~ compare ]]; then
  [ -x "$SERVER_PLAIN" ] || cargo build --release -p querytap-server --bin querytapd --features bench-plain-store \
    --target-dir "$ROOT/target/bench-plain" --manifest-path "$ROOT/Cargo.toml"
fi

# Starts querytapd with one listener, a fresh store and its event stream clients.
# core: no clients, the engine the desktop app runs. server: EVENT_CLIENTS fast clients.
# server-slow: one more client that waits SLOW_MS per message.
start_server() {
  local fast=$1 slow=$2 tls=${3:-off} bin=${4:-$SERVER} dir=$TMP/querytapd
  rm -rf "$dir"
  cat > "$TMP/querytapd.toml" <<EOF
data_dir = "$dir"
[api]
bind = "127.0.0.1:$API_PORT"
[[listener]]
name = "bench"
bind = "127.0.0.1:$PROXY_PORT"
upstream = "$PGHOST_:$PGPORT_"
tls_mode = "$tls"
capture = "parameters"
EOF
  QUERYTAP_LOG=warn "$bin" --config "$TMP/querytapd.toml" > "$TMP/server.out" 2>&1 &
  PROXY_PID=$!
  for _ in $(seq 1 50); do
    [ -s "$dir/initial-admin-token" ] && curl -fs "http://127.0.0.1:$API_PORT/readyz" > /dev/null && break
    sleep 0.2
  done
  TOKEN=$(cat "$dir/initial-admin-token")
  "$CLIENTS" "ws://127.0.0.1:$API_PORT/v1/events" "$TOKEN" --clients "$fast" --slow "$slow" --slow-ms "$SLOW_MS" > "$TMP/clients.out" &
  CLIENTS_PID=$!
  sleep 0.5
}

rss_mb() { awk '/VmRSS/{printf "%.0f", $2/1024}' "/proc/$1/status"; }

# variant name -> proxy flags ("direct" and "direct-tls" skip the proxy)
variant_flags() {
  case $1 in
    stmt) echo "--level statements --mask off" ;;
    params) echo "--level parameters --mask rules" ;;
    resp) echo "--level responses --mask rules" ;;
    resp-all) echo "--level responses --mask all" ;;
    tls) echo "--level parameters --mask rules --tls no-verify" ;;
  esac
}

# run_case group workload db clients variant pgbench-args...
run_case() {
  local group=$1 workload=$2 db=$3 clients=$4 variant=$5; shift 5
  local port=$PGPORT_ cpu="-" peak="-" dropped="-" sslmode=disable lagged="-" growth="-" server=""
  PROXY_PID=""
  case $variant in
    direct) ;;
    direct-tls) sslmode=require ;;
    core | core-* | server | server-*)
      server=1
      port=$PROXY_PORT
      # -tls: querytapd to the database over TLS. -plain: the store not encrypted.
      case $variant in
        core) start_server 0 0 ;;
        core-tls) start_server 0 0 no-verify ;;
        core-plain) start_server 0 0 off "$SERVER_PLAIN" ;;
        server) start_server "$EVENT_CLIENTS" 0 ;;
        server-tls) start_server "$EVENT_CLIENTS" 0 no-verify ;;
        server-plain) start_server "$EVENT_CLIENTS" 0 off "$SERVER_PLAIN" ;;
        server-slow) start_server "$EVENT_CLIENTS" 1 ;;
      esac
      ;;
    *)
      port=$PROXY_PORT
      # shellcheck disable=SC2046
      "$BIN" "127.0.0.1:$PROXY_PORT" "$PGHOST_:$PGPORT_" $(variant_flags "$variant") > "$TMP/proxy.out" &
      PROXY_PID=$!
      sleep 0.5
      ;;
  esac
  local t0=0
  [ -n "$PROXY_PID" ] && t0=$(awk '{print $14+$15}' /proc/$PROXY_PID/stat)
  # A soak run notes memory after WARMUP seconds, to report growth after warm-up.
  rm -f "$TMP/rss.warm"
  if [ -n "$server" ] && [ -n "${SAMPLE:-}" ]; then
    (sleep "$WARMUP"; rss_mb "$PROXY_PID" > "$TMP/rss.warm") &
  fi
  rm -f "$TMP"/log*
  PGSSLMODE=$sslmode pgbench -n -h "$PGHOST_" -p "$port" -c "$clients" -j "$THREADS" -T "$DUR" \
    -l --log-prefix "$TMP/log" "$@" "$db" > "$TMP/pgbench.out" 2>&1 || { cat "$TMP/pgbench.out"; return 1; }
  if [ -n "$PROXY_PID" ]; then
    local t1; t1=$(awk '{print $14+$15}' /proc/$PROXY_PID/stat)
    cpu=$(awk -v a="$t0" -v b="$t1" -v d="$DUR" -v h="$(getconf CLK_TCK)" 'BEGIN{printf "%.0f", (b-a)/h/d*100}')
    peak=$(awk '/VmHWM/{printf "%.0f", $2/1024}' /proc/$PROXY_PID/status)
    if [ -n "$server" ]; then
      [ -s "$TMP/rss.warm" ] && growth=$(( $(rss_mb "$PROXY_PID") - $(cat "$TMP/rss.warm") ))
      sleep 1  # let the writer and the clients catch up with the last queries
      curl -fs -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:$API_PORT/metrics" > "$TMP/metrics"
      # querytapd notices a lag when it next reads for that client, which waits until the slow
      # client has drained the backlog in its socket. Give it up to LAG_WAIT seconds.
      if [ "$variant" = server-slow ]; then
        for _ in $(seq 1 $((LAG_WAIT * 2))); do
          awk '/^querytap_event_lagged_total/{exit !($2 > 0)}' "$TMP/metrics" && break
          sleep 0.5
          curl -fs -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:$API_PORT/metrics" > "$TMP/metrics"
        done
      fi
      dropped=$(awk '/^querytap_dropped_events_total/{print $2}' "$TMP/metrics")
      kill -INT "$CLIENTS_PID"; wait "$CLIENTS_PID" 2>/dev/null || true; CLIENTS_PID=""
      # Lagged messages the fast clients read, and lags querytapd counted for every client. A
      # slow client reads its lagged message only after the backlog in its socket.
      lagged="$(awk '/^fast/{split($4,a,"="); print a[2]}' "$TMP/clients.out")/$(awk '/^querytap_event_lagged_total/{print $2}' "$TMP/metrics")"
      kill -TERM "$PROXY_PID"; wait "$PROXY_PID" 2>/dev/null || true; PROXY_PID=""
    else
      kill -INT "$PROXY_PID"; wait "$PROXY_PID" 2>/dev/null || true; PROXY_PID=""
      dropped=$(awk '/dropped/{print $4}' "$TMP/proxy.out")
    fi
  fi
  local tps avg
  tps=$(awk '/^tps/{printf "%.0f", $3}' "$TMP/pgbench.out")
  avg=$(awk '/^latency average/{print $4}' "$TMP/pgbench.out")
  local pct
  pct=$(cat "$TMP"/log* | awk '{print $3}' | sort -n | awk '{a[NR]=$1} END{
    printf "%.2f %.2f %.2f", a[int(NR*0.50)+1]/1000, a[int(NR*0.95)+1]/1000, a[int(NR*0.99)+1]/1000}')
  # shellcheck disable=SC2086
  printf "| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |\n" \
    "$group" "$workload" "$db" "$clients" "$variant" "$tps" "$avg" $pct "$cpu" "$peak" "$dropped" "$lagged" "$growth" \
    | tee -a "$RESULTS"
}

has() { [[ " $GROUPS_ " == *" $1 "* ]]; }

# Many connections, three workloads, small database (always in cache).
if has concurrency; then
  for c in 1 10 50 200; do
    for v in direct params resp; do
      run_case concurrency tpcb-prepared b10 $c $v -M prepared
      run_case concurrency select-prepared b10 $c $v -S -M prepared
      run_case concurrency select-simple b10 $c $v -S -M simple
    done
  done
fi

# Fixed request rate, so latency is compared without CPU saturation.
if has rate; then
  for v in direct params resp; do
    run_case rate select-prepared-5k b10 10 $v -S -M prepared -R 5000
    run_case rate tpcb-prepared-1k b10 10 $v -M prepared -R 1000
  done
fi

# Every capture, masking and TLS setting at 10 clients.
if has variants; then
  for v in direct direct-tls stmt params resp resp-all tls; do
    run_case variants select-prepared b10 10 $v -S -M prepared
    run_case variants tpcb-prepared b10 10 $v -M prepared
  done
fi

# Larger databases, 50 clients.
if has dbsize; then
  for db in b100 b500; do
    for rel in pgbench_accounts pgbench_accounts_pkey; do  # warm the cache so runs compare fairly
      psql -h "$PGHOST_" -p "$PGPORT_" -qAtc "create extension if not exists pg_prewarm; select pg_prewarm('$rel', 'read')" "$db" > /dev/null
    done
    for v in direct params resp; do
      run_case dbsize select-prepared $db 50 $v -S -M prepared
      run_case dbsize tpcb-prepared $db 50 $v -M prepared
    done
  done
fi

# Big result sets and big values, 4 clients.
if has large; then
  echo 'select * from pgbench_accounts where aid <= :n;' > "$TMP/rows.sql"
  echo "select repeat('x', :n) as blob;" > "$TMP/blob.sql"
  for v in direct stmt params resp resp-all; do
    run_case large rows-1k b10 4 $v -f "$TMP/rows.sql" -D n=1000
    run_case large rows-100k b10 4 $v -f "$TMP/rows.sql" -D n=100000
    run_case large value-1MB b10 4 $v -f "$TMP/blob.sql" -D n=1048576
    run_case large value-16MB b10 4 $v -f "$TMP/blob.sql" -D n=16777216
  done
fi

# querytapd with its event clients against the same engine without them. Runs alternate and
# repeat, since runs on a shared machine vary by about 10 percent; bench/gate.sh takes medians.
if has server; then
  for c in 10 50; do
    for _ in $(seq 1 "$REPEAT"); do
      for v in core server; do
        run_case server select-prepared b10 $c $v -S -M prepared
      done
    done
  done
  for v in direct server; do
    DUR=$RATE_DUR run_case server select-prepared-5k b10 10 $v -S -M prepared -R 5000
  done
fi

# QueryTap against a direct connection, for the published numbers: select-only and TPC-B like,
# 10 and 50 clients, the database reached over TLS or not, and the store encrypted or not. Each
# round runs every variant once, in turn, so slow spells on the machine hit them all alike.
if has compare; then
  for _ in $(seq 1 "$REPEAT"); do
    for c in 10 50; do
      for v in direct direct-tls core core-tls core-plain server server-tls server-plain; do
        run_case compare select-only b10 $c $v -S -M prepared
        run_case compare tpcb-like b10 $c $v -M prepared
      done
    done
  done
fi

# A new connection for every transaction.
if has churn; then
  for v in direct server; do
    run_case churn select-connect b10 10 $v -S -M simple -C
  done
fi

# One event client that reads slowly next to the fast ones.
if has slow; then
  for _ in $(seq 1 "$REPEAT"); do
    for v in server server-slow; do
      run_case slow select-prepared b10 10 $v -S -M prepared
    done
  done
fi

# A long run at a steady rate, for memory growth and dropped events.
if has soak; then
  DUR=$SOAK SAMPLE=1 run_case soak select-prepared-2k b10 10 server -S -M prepared -R 2000
fi

echo "Results in $RESULTS"
