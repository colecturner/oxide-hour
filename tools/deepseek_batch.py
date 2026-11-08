#!/usr/bin/env python3
"""Run a batch of DeepSeek workers from <batch>/tasks.json (usage: python3 tools/deepseek_batch.py .deepseek/batches/<name> [task ...]) in parallel.
Each task: {name, write(bool), prompt, cwd?(repo-relative checkout), timeout?, session?}
Results: <batch>/<name>.done.json and <batch>/submissions.json."""
import concurrent.futures, json, os, pathlib, subprocess, sys, time
ROOT = pathlib.Path(__file__).resolve().parents[1]
OUT = pathlib.Path(sys.argv[1]).resolve()
COMMON = ('Work only on Iron Dunes. Read AGENTS.md. Preserve all existing dirty work. No commits, pushes, '
  'resets, stashes, installs, cache cleaning or extra agents. Other workers own other files: edit ONLY your owned '
  'files; if a needed edit lies outside them, stop and report it. If a build fails in a file you do not own, wait '
  'a minute and retry rather than editing it. Use the pinned reference/ea-* and reference/community-* files '
  'directly, not recursive checkout searches. cargo comes from the launcher (target/agent-toolchain). Run only '
  'the focused tests named; never the full workspace suite (the final validator owns it). Never weaken an '
  'expected result to make a test pass. Finish with a concise submission: files changed, behaviour changed, '
  'source evidence (file:line), tests run with results, unresolved differences.\n\n')
def run(t):
    cwd = ROOT / t.get('cwd', '.')
    cmd = ['python3', str((ROOT if t.get('launcher') == 'root' else cwd) / 'tools/deepseek_agent.py')]
    if t.get('write'): cmd.append('--write')
    if t.get('session'): cmd += ['--session-id', t['session']]
    cmd += ['--timeout', str(t.get('timeout', 1800)), '-']
    start = time.time()
    with (OUT/f"{t['name']}.jsonl").open('w') as so, (OUT/f"{t['name']}.stderr").open('w') as se:
        env = dict(os.environ); env.setdefault('CARGO_BUILD_JOBS', os.environ.get('DS_CARGO_JOBS', '4'))
        p = subprocess.run(cmd, cwd=cwd, input=COMMON + t['prompt'], text=True, stdout=so, stderr=se, env=env)
    ev = []
    for line in (OUT/f"{t['name']}.jsonl").read_text().splitlines():
        try:
            e = json.loads(line)
            if e.get('type') in ('session', 'final', 'error'): ev.append(e)
        except ValueError: pass
    r = {'task': t['name'], 'exit_code': p.returncode, 'seconds': round(time.time()-start), 'events': ev}
    (OUT/f"{t['name']}.done.json").write_text(json.dumps(r, indent=2))
    print(t['name'], 'finished', p.returncode, r['seconds'], flush=True)
    return r
tasks = json.loads((OUT/'tasks.json').read_text())
only = set(sys.argv[2:])
if only: tasks = [t for t in tasks if t['name'] in only]
with concurrent.futures.ThreadPoolExecutor(max_workers=int(os.environ.get('DS_MAX_WORKERS', '18'))) as pool:
    results = list(pool.map(run, tasks))
prev = OUT/'submissions.json'
old = {r['task']: r for r in json.loads(prev.read_text())} if prev.exists() else {}
old.update({r['task']: r for r in results})
prev.write_text(json.dumps(list(old.values()), indent=2))
print('BATCH_COMPLETE', flush=True)
