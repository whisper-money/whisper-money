#!/usr/bin/env bash
# F4, step 1: the Rust image against a copy of a PHP-migrated database, with nothing the server
# does leaving the machine.
#
#   rust/scripts/f4-local-rehearsal.sh up <dump.gz> [env-file]
#   rust/scripts/f4-local-rehearsal.sh down [--keep-dump]
#
# `up` loads a gzipped mysqldump of one database into a fresh MySQL 8.0 (production's) of its own,
# checks that the image's start-up migrations change neither the schema nor the recorded
# migrations, starts the image's server and prints its URL. `down` removes the containers with
# their data and the network, and deletes the dump (keep it with --keep-dump, to retry `up`).
#
# - The dump and the env file live in ~/.cache/wm-qa/f4 (WM_F4_DIR, mode 700), never in the
#   repository: they hold production data and keys. The env file defaults to prod.env there, mode
#   600, with production's APP_KEY and PASSPORT_PRIVATE_KEY / PASSPORT_PUBLIC_KEY.
# - The env file is mounted as the app's `.env`, so it is read as PHP reads it. On top of it, the
#   database is this one's, mail goes to the log, the queue workers and the scheduler are off, and
#   the Stripe, bank, AI, mail provider, Discord and Sentry keys are blank.
# - DB_QUEUE_PREFIX=rust- and CACHE_PREFIX=rust-cache-, as on every Rust container of the beta and
#   the cutover (rust/README.md at the v1.0.1 tag, "Cutover"): the copy brings PHP's jobs and cached values, and
#   neither app can read the other's.
# - Both containers sit on an internal Docker network: the server reaches nothing outside it,
#   whatever the env file says. The browser that opens the URL is not covered: use an image built
#   as below (no PostHog or Sentry keys baked in).
# - The image is whisper-money-rust:f4-rehearsal (WM_F4_IMAGE), built from Dockerfile.rust:
#   docker build -f Dockerfile.rust --build-arg CARGO_BUILD_JOBS=4 -t whisper-money-rust:f4-rehearsal .
set -euo pipefail

dir="${WM_F4_DIR:-$HOME/.cache/wm-qa/f4}"
image="${WM_F4_IMAGE:-whisper-money-rust:f4-rehearsal}"
# A /24 of its own, so the server's address (and so APP_URL) is known before it starts.
subnet="${WM_F4_SUBNET:-172.31.250.0/24}"
network=wm-f4-rehearsal
db_container=wm-f4-rehearsal-db
app_container=wm-f4-rehearsal-app
database=whisper_money_f4
state="$dir/rehearsal.state"
settings_file="$dir/app-settings.env"

prefix="${subnet%.*/*}"
db_ip="$prefix.2"
app_ip="$prefix.10"
url="http://$app_ip"

fail() {
    echo "ERROR: $1" >&2
    exit 1
}

step() {
    echo "==> $1"
}

# Runs a client in the database container. The password goes by name, off every command line.
db() {
    MYSQL_PWD="$MYSQL_ROOT_PASSWORD" docker exec -i -e MYSQL_PWD "$db_container" "$@"
}

# The first `NAME=value` of a dotenv file, unquoted, without a trailing comment.
dotenv_value() {
    local value
    value=$(grep -m1 -E "^[[:space:]]*(export[[:space:]]+)?$1[[:space:]]*=" "$2" || true)
    value=${value#*=}
    value=${value%$'\r'}
    value=${value#"${value%%[![:space:]]*}"}
    case "$value" in
        \"*) value=${value#\"}; value=${value%%\"*} ;;
        \'*) value=${value#\'}; value=${value%%\'*} ;;
        *) value=${value%%[[:space:]]#*}; value=${value%"${value##*[![:space:]]}"} ;;
    esac
    printf '%s' "$value"
}

# The schema as `migrate` could change it: every table's definition, without the counters a
# running app moves, and the migrations recorded.
schema_snapshot() {
    db mysqldump -uroot --no-data --skip-dump-date --skip-comments --routines --triggers "$database" \
        | sed -E 's/ AUTO_INCREMENT=[0-9]+//'
    db mysql -uroot -N -e "SELECT migration, batch FROM migrations ORDER BY id" "$database"
}

# What the app container gets on top of the env file, in a file only we can read. Blank values
# win over the file's, in Rust as in PHP. The entrypoint reads APP_KEY from the process, and makes
# up a new one without it.
write_app_settings() {
    local blank
    {
        printf '%s\n' \
            "APP_KEY=$(dotenv_value APP_KEY "$env_file")" \
            "DB_CONNECTION=mysql" "DB_HOST=$db_container" "DB_PORT=3306" "DB_DATABASE=$database" \
            "DB_USERNAME=root" "DB_PASSWORD=$MYSQL_ROOT_PASSWORD" \
            "APP_URL=$url" "SESSION_DOMAIN=" "SESSION_SECURE_COOKIE=false" \
            "MAIL_MAILER=log" "LOG_LEVEL=info" \
            "RUN_MIGRATIONS=true" "RUN_WORKERS=false" "RUN_SCHEDULER=false" \
            "LOG_CHANNEL=stderr" "SESSION_DRIVER=database" "CACHE_STORE=database" "QUEUE_CONNECTION=database" \
            "DB_QUEUE_PREFIX=rust-" "CACHE_PREFIX=rust-cache-"
        for blank in DB_URL DATABASE_URL DB_WRITE_URL DB_READ_HOSTS PROD_DB_URL \
            STRIPE_KEY STRIPE_SECRET STRIPE_WEBHOOK_SECRET \
            ENABLEBANKING_APP_ID GEMINI_API_KEY OLLAMA_API_KEY OPENAI_COMPATIBLE_API_KEY TYPESAFE_API_KEY \
            RESEND_API_KEY AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN \
            DISCORD_WEBHOOK_URL DISCORD_AI_COHORT_WEBHOOK_URL SENTRY_LARAVEL_DSN SENTRY_DSN; do
            echo "$blank="
        done
    } > "$settings_file"
}

# The image, on the internal network. The server runs as www-data, so its `.env` is a copy anyone
# may read, in a directory only we can open.
run_app() {
    docker run --network "$network" -v "$dir/app.env:/app/.env:ro" --env-file "$settings_file" "$@"
}

up() {
    local dump="${1:-}" attempt
    env_file="${2:-$dir/prod.env}"

    [ -n "$dump" ] || fail "Usage: $0 up <dump.gz> [env-file]"
    [ ! -e "$state" ] || fail "A rehearsal is already up ($state). Run '$0 down' first."
    if docker network inspect "$network" >/dev/null 2>&1 \
        || docker container inspect "$db_container" >/dev/null 2>&1 \
        || docker container inspect "$app_container" >/dev/null 2>&1; then
        fail "Another rehearsal's containers are up (another WM_F4_DIR?): run 'down' from its directory."
    fi
    [ "$(stat -c %a "$dir")" = 700 ] || fail "$dir holds production data: chmod 700 it first."
    dump=$(realpath "$dump")
    env_file=$(realpath "$env_file")
    [[ "$dump" == "$(realpath "$dir")"/* ]] || fail "Copy the dump to $dir first: 'down' deletes it from there, and only there."
    [ "$dump" != "$env_file" ] || fail "That is the env file, not a dump: $0 up <dump.gz> [env-file]"
    [ -f "$env_file" ] || fail "No env file at $env_file."
    [ "$(stat -c %a "$env_file")" = 600 ] || fail "$env_file holds keys: chmod 600 it first."
    [[ "$(dotenv_value APP_KEY "$env_file")" == base64:* ]] || fail "$env_file has no base64: APP_KEY: without production's, nothing it encrypted can be read."
    if [ -z "$(dotenv_value PASSPORT_PRIVATE_KEY "$env_file")" ] || [ -z "$(dotenv_value PASSPORT_PUBLIC_KEY "$env_file")" ]; then
        echo "WARNING: $env_file has no PASSPORT_PRIVATE_KEY / PASSPORT_PUBLIC_KEY: the server makes up new OAuth keys, and refuses production's API and MCP tokens." >&2
    fi
    gzip -t "$dump" 2>/dev/null || fail "$dump isn't a whole gzip file."
    [ "$(gunzip -c "$dump" | grep -c '^USE `' || true)" -le 1 ] || fail "$dump holds several databases: dump only the app's."
    docker image inspect "$image" >/dev/null 2>&1 || fail "No image $image. Build it from Dockerfile.rust (see the top of this script)."

    export MYSQL_ROOT_PASSWORD
    MYSQL_ROOT_PASSWORD=$(openssl rand -hex 16)
    umask 077
    printf 'dump=%q\nMYSQL_ROOT_PASSWORD=%q\n' "$dump" "$MYSQL_ROOT_PASSWORD" > "$state"
    trap '[ $? -eq 0 ] || echo "The copy is still loaded: run '\''$0 down --keep-dump'\'' to retry, or '\''$0 down'\''." >&2' EXIT
    write_app_settings
    install -m 644 "$env_file" "$dir/app.env"

    step "Starting MySQL 8.0 on an internal network ($subnet)"
    docker network create --internal --subnet "$subnet" "$network" >/dev/null
    # No binary log: the rows would outlive the database in it.
    docker run -d --name "$db_container" --network "$network" --ip "$db_ip" \
        -e MYSQL_ROOT_PASSWORD mysql:8.0 --skip-log-bin >/dev/null
    for attempt in $(seq 60); do
        # TCP only answers once the image's first-start initialisation is over.
        if db mysql -uroot -h127.0.0.1 -e "SELECT 1" >/dev/null 2>&1; then
            break
        fi
        [ "$attempt" -lt 60 ] || fail "MySQL didn't start: docker logs $db_container"
        sleep 2
    done

    step "Loading $(basename "$dump") into a new database, $database"
    db mysql -uroot -e "CREATE DATABASE \`$database\` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    # A dump made with --databases names its database: this one goes to ours.
    gunzip -c "$dump" | sed -E '/^(CREATE DATABASE|USE `)/d' \
        | db mysql -uroot --default-character-set=utf8mb4 "$database"

    step "Checking the schema without changing it (schema:check, migrate:status)"
    run_app --rm "$image" whisper-money schema:check
    run_app --rm "$image" whisper-money migrate:status | tee "$dir/migrate-status.txt"
    if grep -q -i pending "$dir/migrate-status.txt"; then
        fail "Rust has migrations this database lacks: its start-up 'migrate' would change it."
    fi
    schema_snapshot > "$dir/schema-before.sql"

    step "Starting the server (start-up migrations on, no workers, no scheduler)"
    run_app -d --name "$app_container" --ip "$app_ip" "$image" >/dev/null
    for attempt in $(seq 90); do
        if curl -fsS -o /dev/null "$url/up" 2>/dev/null; then
            break
        fi
        if [ "$(docker inspect -f '{{.State.Running}}' "$app_container")" != true ]; then
            docker logs --tail 40 "$app_container" >&2
            fail "The server stopped."
        fi
        [ "$attempt" -lt 90 ] || fail "The server didn't answer /up: docker logs $app_container"
        sleep 2
    done

    schema_snapshot > "$dir/schema-after.sql"
    if ! diff -q "$dir/schema-before.sql" "$dir/schema-after.sql" >/dev/null; then
        diff "$dir/schema-before.sql" "$dir/schema-after.sql" | head -40 >&2
        fail "The start-up 'migrate' changed the schema of a PHP-migrated database."
    fi
    echo "    The start-up 'migrate' changed neither the schema nor the recorded migrations."

    echo
    echo "Rust is serving the copy at $url (on this machine; from another, through 'ssh -D 1080' to it"
    echo "and a SOCKS proxy at localhost:1080 in the browser). Mail is in: docker logs -f $app_container"
    echo "Clean up with: $0 down"
}

down() {
    local keep_dump="${1:-}"
    [ -z "$keep_dump" ] || [ "$keep_dump" = --keep-dump ] || fail "Usage: $0 down [--keep-dump]"
    [ -f "$state" ] || fail "No rehearsal is up ($state)."
    # shellcheck source=/dev/null
    source "$state"

    step "Removing the containers with their data, and the network"
    docker rm -f -v "$app_container" "$db_container" >/dev/null 2>&1 || true
    docker network rm "$network" >/dev/null 2>&1 || true
    if docker container inspect "$db_container" >/dev/null 2>&1 \
        || docker container inspect "$app_container" >/dev/null 2>&1 \
        || docker network inspect "$network" >/dev/null 2>&1; then
        fail "Docker didn't remove everything: run '$0 down' again."
    fi

    step "Deleting what 'up' wrote"
    rm -f "$dir/app.env" "$settings_file" "$dir/schema-before.sql" "$dir/schema-after.sql" "$dir/migrate-status.txt"
    if [ -n "$keep_dump" ]; then
        echo "    Kept $dump."
    elif [[ "$dump" == "$(realpath "$dir")"/* ]]; then
        rm -f "$dump"
        echo "    Deleted $dump."
    fi
    rm -f "$state"
    echo "Done. Once F4 is over, also delete the env file and the export you copied the dump from."
}

case "${1:-}" in
    up) shift; up "$@" ;;
    down) shift; down "$@" ;;
    *) fail "Usage: $0 up <dump.gz> [env-file] | $0 down [--keep-dump]" ;;
esac
