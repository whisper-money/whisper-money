#!/usr/bin/env bash
# Measures one CI run of the PR from this branch to v1.x.
#   .auto/measure.sh            push HEAD, wait for its pull_request run, measure it
#   .auto/measure.sh <run-id>   measure an existing run (no push)
# Emits METRIC lines: wall_s (primary: run created -> last job completed),
# all_passed (1/0), per-job seconds, and the critical-path job.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
REPO=whisper-money/whisper-money

if [ $# -ge 1 ]; then
  run_id=$1
else
  sha=$(git rev-parse HEAD)
  # Quiet window: wait (up to 20 min) until no other CI run of the repo is going,
  # as they share the 20-job limit and their load shows up here as queue time.
  for _ in $(seq 1 40); do
    busy=$(gh api "repos/$REPO/actions/runs?status=in_progress&per_page=50" --jq '[.workflow_runs[] | select(.head_branch != "autoresearch/ci-time")] | length' || echo 99)
    queued=$(gh api "repos/$REPO/actions/runs?status=queued&per_page=50" --jq '[.workflow_runs[] | select(.head_branch != "autoresearch/ci-time")] | length' || echo 99)
    [ "$((busy + queued))" -eq 0 ] && break
    sleep 30
  done
  echo "other runs going at push: $((busy + queued))"
  # Never two runs at once: cancel whatever is still going on this branch.
  for old in $(gh run list -R $REPO --branch autoresearch/ci-time --status in_progress --json databaseId,headSha --jq "map(select(.headSha!=\"$sha\"))[].databaseId") \
             $(gh run list -R $REPO --branch autoresearch/ci-time --status queued --json databaseId,headSha --jq "map(select(.headSha!=\"$sha\"))[].databaseId"); do
    gh run cancel -R $REPO "$old" || true
  done
  git push -q -f origin HEAD:refs/heads/autoresearch/ci-time
  run_id=""
  for _ in $(seq 1 60); do
    run_id=$(gh run list -R $REPO --workflow ci.yml --branch autoresearch/ci-time --event pull_request \
      --json databaseId,headSha --jq "map(select(.headSha==\"$sha\"))[0].databaseId // empty")
    [ -n "$run_id" ] && break
    sleep 10
  done
  [ -n "$run_id" ] || { echo "no run for $sha"; exit 1; }
  echo "run: https://github.com/$REPO/actions/runs/$run_id"
  while [ "$(gh run view -R $REPO "$run_id" --json status --jq .status)" != completed ]; do sleep 30; done
fi

json=$(gh run view -R $REPO "$run_id" --json createdAt,conclusion,jobs,url)
# Noise tag: other runs of the repo overlapping this one (they share the 20-job limit).
window=$(jq -r '[.createdAt, ([.jobs[].completedAt // empty] | max)] | @tsv' <<<"$json")
read -r t0 t1 <<<"$window"
overlap=$(gh api "repos/$REPO/actions/runs?per_page=50&created=>$(date -u -d "$t0 - 40 min" +%Y-%m-%dT%H:%M:%SZ)" \
  --jq "[.workflow_runs[] | select(.id != $run_id and .created_at < \"$t1\" and .updated_at > \"$t0\")] | length")
echo "METRIC overlap_runs=$overlap"
# Queue-free critical path, from the needs graph of ci.yml at the run's commit.
sha=$(gh run view -R $REPO "$run_id" --json headSha --jq .headSha)
git show "$sha:.github/workflows/ci.yml" > "${TMPDIR:-/tmp}/ci-$sha.yml"
python3 .auto/ideal.py "${TMPDIR:-/tmp}/ci-$sha.yml" <<<"$json" || true
echo "url: $(jq -r .url <<<"$json")  conclusion: $(jq -r .conclusion <<<"$json")"
jq -r '
  # The draft PR title "[do not merge] CI benchmark" fails only the linter step
  # "Conventional PR title" (by design); any other failed step counts.
  def ok: .conclusion == "success" or ([.steps[] | select(.conclusion == "failure") | .name] == ["Conventional PR title"]);
  (.createdAt|fromdate) as $c
  | [.jobs[] | select(.completedAt != null and .startedAt != null and .conclusion != "skipped")] as $j
  | ($j | max_by(.completedAt|fromdate)) as $last
  | "METRIC wall_s=\(($last.completedAt|fromdate) - $c)",
    "METRIC all_passed=\(if ($j|all(ok)) then 1 else 0 end)",
    # One metric per job; matrix shards ("tests-shard (2)", "parity-rust (feature-1)")
    # fold into their group, keeping the slowest shard.
    ($j | map({k: (.name | sub("-shard";"") | sub("[- ]\\(?[0-9]+\\)?$";"") | sub("-[0-9]+\\)$";")") | gsub("[^A-Za-z0-9]+";"_") | sub("_$";"")),
                v: ((.completedAt|fromdate)-(.startedAt|fromdate))})
        | group_by(.k)[] | "METRIC job_\(.[0].k)_s=\(map(.v)|max)"),
    "critical_path_last_job: \($last.name)",
    "ends (s after run created): \([$j[] | {n: .name, e: ((.completedAt|fromdate) - $c)}] | sort_by(-.e) | .[0:8] | map("\(.n)=\(.e)") | join(", "))",
    ($j[] | select(ok|not) | "FAILED: \(.name) (\(.conclusion))")
' <<<"$json"
