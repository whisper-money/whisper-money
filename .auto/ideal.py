"""Queue-free critical path of a run: each job starts when its `needs` are done.

usage: gh run view <id> --json jobs | python3 .auto/ideal.py <ci.yml at that commit>
"""
import json, sys, datetime, yaml

def ts(s):
    return datetime.datetime.fromisoformat(s.replace('Z', '+00:00')).timestamp()

spec = yaml.safe_load(open(sys.argv[1]))['jobs']
jobs = json.load(sys.stdin)['jobs']
dur = {}
for j in jobs:
    if j['conclusion'] == 'skipped' or not j.get('startedAt') or not j.get('completedAt'):
        continue
    group = j['name'].split(' (')[0]
    dur[group] = max(dur.get(group, 0), ts(j['completedAt']) - ts(j['startedAt']))
end = {}
def finish(g):
    if g not in end:
        needs = spec.get(g, {}).get('needs', [])
        needs = [needs] if isinstance(needs, str) else needs
        end[g] = max([finish(n) for n in needs if n in dur] or [0]) + dur[g]
    return end[g]
last = max(dur, key=finish)
path, g = [], last
while g:
    path.append(f"{g}={round(dur[g])}")
    needs = spec.get(g, {}).get('needs', [])
    needs = [n for n in ([needs] if isinstance(needs, str) else needs) if n in dur]
    g = max(needs, key=finish) if needs else None
print(f"METRIC ideal_s={round(end[last])}")
print("ideal_path: " + " <- ".join(path))
