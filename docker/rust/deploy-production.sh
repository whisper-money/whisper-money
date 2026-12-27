#!/bin/bash
# Deploys an image tag to production through Coolify's API (README.md, "Deploying production"):
#
#     deploy-production.sh rust-<commit>
#
# The worker goes first, and the web only once it's up: the worker is the one that migrates, and a web
# container doesn't start on a database that lacks a migration.
set -euo pipefail

tag=$1

if [ -z "${COOLIFY_API_URL:-}" ] || [ -z "${COOLIFY_API_TOKEN:-}" ]; then
    echo "::notice title=Production was not deployed::Set the COOLIFY_API_URL and COOLIFY_API_TOKEN secrets to deploy $tag from CI (docker/rust/README.md)."
    exit 0
fi

fail() {
    echo "::error title=Production deploy failed::$1"
    exit 1
}

response=$(mktemp)

# Leaves the answer in $response. Never print it whole: a deployment's has its logs. Nor curl's errors,
# which name the server.
api() {
    curl --silent --fail-with-body --connect-timeout 10 --max-time 30 --retry 3 --retry-connrefused \
        --header "Authorization: Bearer $COOLIFY_API_TOKEN" --header 'Accept: application/json' \
        --output "$response" --request "$1" "${COOLIFY_API_URL%/}/api/v1$2" "${@:3}"
}

message() {
    jq -r '.message // empty' "$response" 2> /dev/null || true
}

deploy() {
    local name=$1 uuid=$2 deployment status last='' deadline

    api GET "/applications/$uuid" || fail "$name: Coolify didn't return the application (curl exit $?). $(message)"
    # Without it Coolify takes any container that starts for a good one, and stops the old one.
    jq -e '.health_check_enabled == true' "$response" > /dev/null \
        || fail "$name: its health check is off in Coolify, so a broken image would replace the running one. Turn it on (/up, port 80)."
    # With any of these Coolify stops the old container first, and doesn't wait for the health check.
    jq -e '(.ports_mappings // "") == "" and ((.custom_docker_run_options // "") | contains("--ip") | not)
            and .settings.is_consistent_container_name_enabled != true' "$response" > /dev/null \
        || fail "$name: Coolify can't do a rolling update of it. Remove its port mappings, consistent container name or --ip option."

    api PATCH "/applications/$uuid" --json "{\"docker_registry_image_tag\": \"$tag\"}" \
        || fail "$name: Coolify didn't take the tag $tag (curl exit $?). $(message)"

    # POST: newer versions of Coolify refuse GET here. `force`, or Coolify answers with the deployment
    # already running, if any, which may be of the previous tag.
    api POST "/deploy?uuid=$uuid&force=true" || fail "$name: Coolify didn't start the deployment (curl exit $?). $(message)"
    deployment=$(jq -r '.deployments[0].deployment_uuid // empty' "$response")
    [ -n "$deployment" ] || fail "$name: Coolify started no deployment. $(jq -r '.deployments[0].message // empty' "$response")"
    echo "$name: deployment $deployment of $tag"

    deadline=$((SECONDS + ${DEPLOY_TIMEOUT:-600}))
    while [ $SECONDS -lt $deadline ]; do
        # An answer that doesn't come is asked for again: the deployment goes on without us.
        status=$(api GET "/deployments/$deployment" && jq -r '.status' "$response") || status=unknown
        [ "$status" = "$last" ] || echo "$name: $status"
        last=$status
        case "$status" in
            finished) return ;;
            failed | cancelled* | skipped) fail "$name: the deployment ended as $status. Its log is in Coolify." ;;
        esac
        sleep "${POLL_INTERVAL:-10}"
    done
    fail "$name: the deployment didn't end in time (last status: $status). It may still end: look at it in Coolify."
}

deploy wm-rust-worker "$WORKER_UUID"
deploy wm-web "$WEB_UUID"

curl --silent --show-error --fail --max-time 10 --retry 5 --retry-delay 5 --retry-all-errors --output /dev/null "$HEALTH_URL" \
    || fail "$HEALTH_URL doesn't answer 200 after the deploy."
echo "::notice title=Production deployed::$tag"
