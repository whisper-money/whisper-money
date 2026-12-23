#!/bin/bash
set -euo pipefail

# What runs in the container runs as www-data, so every file it creates (daily logs) stays writable.
app() {
    setpriv --reuid=www-data --regid=www-data --init-groups env HOME=/tmp whisper-money "$@"
}

fail() {
    echo "ERROR: $1" >&2
    exit 1
}

# Values the PHP app runs with and Rust doesn't (docker/rust/README.md). Some would only show as
# failed requests or lost jobs, so the container doesn't start with them.
case "${LOG_CHANNEL:-}" in
    *stack* | *single*) fail "LOG_CHANNEL=$LOG_CHANNEL is PHP's. Use stderr (or daily)." ;;
esac
case "${SESSION_DRIVER:-}" in
    database | file | cookie) ;;
    *) fail "SESSION_DRIVER=${SESSION_DRIVER:-} doesn't work on Rust. Use database (or file, or cookie)." ;;
esac
[ "${CACHE_STORE:-}" = database ] || fail "CACHE_STORE must be database: the server, the workers and the scheduler share their locks there."
[ "${QUEUE_CONNECTION:-}" = database ] || fail "QUEUE_CONNECTION must be database: it's the queue the workers read."

# What this container does besides serving the web. supervisord.conf reads the last two. Only `true`
# and `false`, so a typo can't migrate a database it mustn't.
export RUN_MIGRATIONS="${RUN_MIGRATIONS:-true}" RUN_WORKERS="${RUN_WORKERS:-true}" RUN_SCHEDULER="${RUN_SCHEDULER:-true}"
for switch in RUN_MIGRATIONS RUN_WORKERS RUN_SCHEDULER; do
    case "${!switch}" in
        true | false) ;;
        *) fail "$switch=${!switch} must be true or false." ;;
    esac
done

storage=/app/storage
mkdir -p $storage/app/public $storage/app/private $storage/framework/sessions $storage/logs

if [[ "${APP_KEY:-}" != base64:* ]]; then
    [ -z "${APP_KEY:-}" ] || fail "APP_KEY must start with base64:."
    APP_KEY=$(whisper-money key:generate --show)
    export APP_KEY
    echo "=================================================="
    echo "IMPORTANT: no APP_KEY set. Save this one in your environment, or what it encrypts is lost on the next start:"
    echo "APP_KEY=$APP_KEY"
    echo "=================================================="
fi

# The keys OAuth tokens are signed with, as `passport:keys` writes them.
if [ -z "${PASSPORT_PRIVATE_KEY:-}" ] && [ ! -f $storage/oauth-private.key ]; then
    echo "Generating the OAuth keys..."
    openssl genrsa -out $storage/oauth-private.key 4096
    openssl rsa -in $storage/oauth-private.key -pubout -out $storage/oauth-public.key
fi

chown -R www-data:www-data $storage
for key in $storage/oauth-private.key $storage/oauth-public.key; do
    [ ! -f "$key" ] || chmod 600 "$key"
done

echo "Waiting for the database..."
for attempt in $(seq 30); do
    if status=$(app migrate:status 2>&1); then
        break
    fi
    [ "$attempt" -lt 30 ] || fail "The database didn't answer: $status"
    sleep 2
done

if [ "$RUN_MIGRATIONS" = true ]; then
    echo "Running migrations..."
    app migrate --force
else
    echo "Checking the schema (RUN_MIGRATIONS=false)..."
    # `schema:check` compares PHP's migrations; `migrate:status` lists Rust's own.
    app schema:check && [[ "$status" != *pending* ]] \
        || fail "The database lacks migrations this image needs, and RUN_MIGRATIONS=false. Migrate it first, from the app that owns it."
fi

exec supervisord -c /etc/supervisor/supervisord.conf
