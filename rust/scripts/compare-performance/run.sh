#!/bin/bash
# Compares the production images of the PHP app and the Rust backend on this machine: queries per
# page and response times under a short load, both on one MySQL with the same seeded account. Prints
# a Markdown report. Nothing leaves the machine: the containers' network has no way out.
#
#   docker build -f Dockerfile.production -t whisper-money-php .
#   docker build -f Dockerfile.rust -t whisper-money-rust .
#   composer install
#   rust/scripts/compare-performance/run.sh > report.md
#
# The containers and the network are removed at the end; KEEP=1 leaves them up.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=${REPO:-$(cd "$here/../../.." && pwd)}
php_image=${PHP_IMAGE:-whisper-money-php}
rust_image=${RUST_IMAGE:-whisper-money-rust}
net=wm-compare
email=compare@whisper.test
password=compare-password
key="base64:MDEyMzQ1Njc4OTAxMjM0NTY3ODkwMTIzNDU2Nzg5MDE="

cleanup() {
    docker rm -fv $net-php $net-rust $net-mysql >/dev/null 2>&1 || true
    docker network rm $net >/dev/null 2>&1 || true
}
log() { echo "$@" >&2; }

cleanup
[ -n "${KEEP:-}" ] || trap cleanup EXIT
docker network create --internal $net >/dev/null

docker run -d --name $net-mysql --network $net --cpuset-cpus "${MYSQL_CPUS:-4,5}" --tmpfs /var/lib/mysql \
    -e MYSQL_ROOT_PASSWORD=root -e MYSQL_DATABASE=whisper_money mysql:8.0 >/dev/null
until docker exec $net-mysql mysqladmin -uroot -proot -h127.0.0.1 ping >/dev/null 2>&1; do sleep 1; done

# start <php|rust> <image> [docker run arguments]
start() {
    local name=$1 image=$2
    shift 2
    docker run -d --name $net-"$name" --network $net --network-alias "$name.test" \
        --cpuset-cpus "${APP_CPUS:-0-3}" --memory 4g \
        -e APP_NAME="Whisper Money" -e APP_ENV=production -e APP_DEBUG=false -e APP_KEY=$key \
        -e APP_URL="http://$name.test" -e LOG_LEVEL=error -e DB_CONNECTION=mysql -e DB_HOST=$net-mysql \
        -e DB_DATABASE=whisper_money -e DB_USERNAME=root -e DB_PASSWORD=root -e QUEUE_CONNECTION=database \
        -e MAIL_MAILER=log -e SUBSCRIPTIONS_ENABLED=false "$@" "$image" >/dev/null
    for _ in $(seq 120); do
        docker exec $net-"$name" curl -fsS -o /dev/null http://localhost/up 2>/dev/null && return
        sleep 1
    done
    docker logs --tail 40 $net-"$name" >&2
    exit 1
}

# One after the other: both migrate the database when they start.
log "Starting PHP..."
start php "$php_image" -e LOG_CHANNEL=stack -e LOG_STACK=single -e CACHE_STORE=redis -e SESSION_DRIVER=redis \
    -e REDIS_HOST=127.0.0.1
log "Starting Rust..."
start rust "$rust_image"


# Only the requests are compared: the workers and the scheduler poll the same tables.
for name in php rust; do
    docker exec $net-$name supervisorctl status | awk '$1 ~ /queue-worker|scheduler/ {print $1}' |
        xargs docker exec $net-$name supervisorctl stop >&2
done

# The seeder needs Faker, which the production image leaves out: it borrows the checkout's packages.
log "Seeding the account..."
docker run --rm --network $net --entrypoint php -v "$repo/vendor:/app/vendor:ro" -w /app \
    -e APP_ENV=production -e APP_KEY=$key -e APP_URL=http://php.test -e DB_CONNECTION=mysql \
    -e DB_HOST=$net-mysql -e DB_DATABASE=whisper_money -e DB_USERNAME=root -e DB_PASSWORD=root \
    -e CACHE_STORE=array -e QUEUE_CONNECTION=database -e MAIL_MAILER=log -e SUBSCRIPTIONS_ENABLED=false \
    "$php_image" artisan demo:reset --email=$email --password=$password >&2

log "Load before: $(cut -d" " -f1-3 /proc/loadavg)"
docker run --rm --network $net --cpuset-cpus "${CLIENT_CPUS:-6,7}" -v "$here":/compare:ro \
    -e EMAIL=$email -e PASSWORD=$password -e ROUNDS="${ROUNDS:-3}" -e REQUESTS="${REQUESTS:-60}" \
    -e CONCURRENCY="${CONCURRENCY:-4}" -e MYSQL_HOST=$net-mysql oven/bun:1.4.5 bun /compare/client.ts

# Builds or tests running at the same time make the slowest requests, and so the p95, meaningless.
log "Load after: $(cut -d" " -f1-3 /proc/loadavg)"
log "Memory after the load:"
docker stats --no-stream --format '{{.Name}} {{.MemUsage}}' $net-php $net-rust >&2
