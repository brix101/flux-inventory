#!/usr/bin/env bash
# Proves the stock engine's locks (Sprint 8) and the company access lock (Sprint 14) against a
# real database: creates a throwaway database, flux_stock_locks, on the server that .env's
# DATABASE_URL points at (same user and password), migrates it, runs the ignored tests in
# tests/it/stock_locks.rs and tests/it/access_locks.rs against it, and drops it again, even when
# something fails. It never touches the database DATABASE_URL names.
#
# DATABASE_URL is read the way the app reads it: from the shell when set there, otherwise the
# first DATABASE_URL line of .env. Its server must be local (localhost or 127.0.0.1).
#
#   scripts/check-stock-locks.sh
set -euo pipefail

cd "$(dirname "$0")/.."

# The only database the test runs on: keep in step with testing::STOCK_LOCKS_DATABASE (src/testing.rs).
LOCKS_DB=flux_stock_locks

dev_url=${DATABASE_URL:-$(grep -m 1 -E '^DATABASE_URL=' .env 2>/dev/null | cut -d= -f2- | tr -d "\"'" || true)}
if [[ -z "$dev_url" ]]; then
    echo "No DATABASE_URL in .env." >&2
    exit 1
fi
base=${dev_url%%\?*}
dev_db=${base##*/}
server=${base%/*}
# postgres://user:secret@host:port -> host
host=${server#*://}
host=${host##*@}
host=${host%%:*}
if [[ "$host" != "localhost" && "$host" != "127.0.0.1" ]]; then
    echo "DATABASE_URL points at '$host'; this script only creates and drops databases on a local server (localhost or 127.0.0.1)." >&2
    exit 1
fi
if [[ "$dev_db" == "$LOCKS_DB" ]]; then
    echo "The development database is called $LOCKS_DB; refusing to drop it." >&2
    exit 1
fi
locks_url="$server/$LOCKS_DB"
admin_url="$server/postgres"

drop_database() {
    psql "$admin_url" -q -v ON_ERROR_STOP=1 -c "drop database if exists $LOCKS_DB with (force)" >/dev/null
}
trap drop_database EXIT

drop_database
psql "$admin_url" -q -v ON_ERROR_STOP=1 -c "create database $LOCKS_DB" >/dev/null
echo "Created $LOCKS_DB; migrating it."
DATABASE_URL="$locks_url" cargo run --quiet -- migrate:fresh --force
if [[ "$(psql "$locks_url" -tAc "select to_regclass('stock_moves') is not null")" != "t" ]]; then
    echo "$LOCKS_DB wasn't migrated." >&2
    exit 1
fi

echo "Running the lock checks on $LOCKS_DB."
STOCK_LOCKS_DATABASE_URL="$locks_url" cargo test --test it stock_locks:: -- --ignored --test-threads=1 --nocapture
# The company access lock (access::lock_access): group, member and override saves queue up.
STOCK_LOCKS_DATABASE_URL="$locks_url" cargo test --test it access_locks:: -- --ignored --test-threads=1 --nocapture
