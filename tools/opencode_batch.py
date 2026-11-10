#!/usr/bin/env python3
"""Run a batch of opencode workers from <batch>/tasks.json in parallel (DS_MAX_WORKERS, default 6).

usage: python3 tools/opencode_batch.py /abs/.deepseek/batches/<name> [task ...]
Task: {name, write(bool), prompt, cwd?(repo-relative checkout), timeout?, session?, env?}
Read-only tasks run opencode's `plan` agent, writers its `build` agent, with the scoped
permissions in tools/opencode_workers.json (no blanket --auto).
Env: OPENCODE_CLI (binary), OPENCODE_MODEL (default opencode-go/deepseek-v4.1-flash#max).
Results use the same shape as tools/deepseek_batch.py: <name>.jsonl (raw events),
<name>.done.json and submissions.json with session/final/error events."""
import concurrent.futures, glob, json, os, pathlib, subprocess, sys, time
ROOT = pathlib.Path(__file__).resolve().parents[1]
OUT = pathlib.Path(sys.argv[1]).resolve()
CLI = os.environ.get('OPENCODE_CLI') or (sorted(glob.glob(os.path.expanduser(
    '~/.config/ai.opencode.desktop/cli/*/opencode-cli'))) or ['opencode'])[-1]
MODEL = os.environ.get('OPENCODE_MODEL', 'opencode-go/deepseek-v4.1-flash#max')
COMMON = ('Work only on Iron Dunes in the current directory. Read AGENTS.md. Preserve all existing dirty work. '
  'No commits, pushes, resets, stashes, installs, cache cleaning or subagents. Other workers own other files: edit '
  'ONLY your owned files; if a needed edit lies outside them, stop and report it. If a build fails in a file you '
  'do not own, wait a minute and retry rather than editing it. Use the pinned reference/ea-* and '
  'reference/community-* files directly, not recursive checkout searches. cargo is already on PATH with '
  'CARGO_HOME/CARGO_TARGET_DIR set; never install toolchains. Run only the focused tests named; never the full '
  'workspace suite unless you are the final validator. Never weaken an expected result to make a test pass. '
  'Finish with a concise submission: files changed, behaviour changed, source evidence (file:line), tests run '
  'with results, unresolved differences.\n\n')

def env_for(cwd, extra=None):
    tc = cwd / 'target/agent-toolchain'
    if not tc.exists(): tc = ROOT / 'target/agent-toolchain'
    e = dict(os.environ, CARGO_HOME=str(tc/'cargo'), RUSTUP_HOME=str(tc/'rustup'),
             CARGO_TARGET_DIR=str(cwd/'target/codex'))
    # tc/limit/cargo (when present) caps concurrent cargo runs across all
    # workers (CARGO_SLOTS, default 6): 18 parallel builds exhausted memory.
    e['PATH'] = f"{tc/'limit'}:{tc/'cargo/bin'}:{e['PATH']}"
    e.setdefault('CARGO_BUILD_JOBS', os.environ.get('DS_CARGO_JOBS', '4'))
    # A task's `env` (e.g. the opt-in IRON_DUNES_INSTALL gates): the permission
    # allowlist only matches commands starting with `cargo`, so workers cannot
    # prefix environment variables themselves.
    e.update(extra or {})
    e['OPENCODE_CONFIG'] = str(ROOT/'tools/opencode_workers.json')  # scoped permissions, no --auto
    return e

def interrupt(raw):
    """Stop a timed-out session on the server: killing the client leaves it running there."""
    for line in raw.read_text().splitlines():
        try: sid = json.loads(line).get('sessionID')
        except ValueError: continue
        if sid:
            subprocess.run([CLI, 'api', 'session.interrupt', '--param', f'sessionID={sid}'],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60)
            return

def run(t, attempt=0):
    r = run_once(t)
    errs = [e['error'] for e in r['events'] if e['type'] == 'error']
    final = r['events'][-1]['text']
    overloaded = any(isinstance(x, dict) and 'rate-limit' in str(x.get('type', '')) for x in errs)
    if overloaded and not final and attempt < 3:
        sid = r['events'][0]['sessionId']
        print(t['name'], 'overloaded; retrying', attempt + 1, flush=True)
        time.sleep(120 * (attempt + 1))
        return run(dict(t, session=sid or t.get('session'),
                        prompt=t['prompt'] if not sid else 'Continue the task from where you stopped.'), attempt + 1)
    return r

def run_once(t):
    cwd = ROOT / t.get('cwd', '.')
    cmd = [CLI, 'run', '-m', t.get('model', MODEL), '--format', 'json',
           '--agent', 'build' if t.get('write') else 'plan', '--title', t['name']]
    if t.get('session'): cmd += ['--session', t['session']]
    start = time.time()
    raw = OUT/f"{t['name']}.jsonl"
    with raw.open('w') as so, (OUT/f"{t['name']}.stderr").open('w') as se:
        try:
            where = (f'YOUR CHECKOUT is {cwd}. Every file you read or edit must be under that directory; '
                     f'use paths relative to it, never {ROOT} paths outside it.\n\n') if cwd != ROOT else ''
            p = subprocess.run(cmd + [COMMON + where + t['prompt']], cwd=cwd, env=env_for(cwd, t.get('env')), stdout=so,
                               stderr=se, stdin=subprocess.DEVNULL, timeout=t.get('timeout', 2400))
            code = p.returncode
        except subprocess.TimeoutExpired:
            code = 124
            interrupt(raw)
    sid, texts, errs, last_msg = None, {}, [], None
    for line in raw.read_text().splitlines():
        try: e = json.loads(line)
        except ValueError: continue
        sid = sid or e.get('sessionID')
        if e.get('type') == 'error': errs.append(e.get('error'))
        part = e.get('part') or {}
        if e.get('type') == 'text' and part.get('text'):
            texts.setdefault(part.get('messageID'), []).append(part['text']); last_msg = part.get('messageID')
    final = '\n'.join(texts.get(last_msg, []))
    ev = [{'type': 'session', 'sessionId': sid, 'cwd': str(cwd)}] + \
         [{'type': 'error', 'error': x} for x in errs] + [{'type': 'final', 'text': final}]
    if code == 0 and (errs or not final): code = 1
    r = {'task': t['name'], 'exit_code': code, 'seconds': round(time.time()-start), 'events': ev}
    (OUT/f"{t['name']}.done.json").write_text(json.dumps(r, indent=2))
    print(t['name'], 'finished', code, r['seconds'], flush=True)
    return r

tasks = json.loads((OUT/'tasks.json').read_text())
only = set(sys.argv[2:])
if only: tasks = [t for t in tasks if t['name'] in only]
with concurrent.futures.ThreadPoolExecutor(max_workers=int(os.environ.get('DS_MAX_WORKERS', '6'))) as pool:
    results = list(pool.map(run, tasks))
prev = OUT/'submissions.json'
old = {r['task']: r for r in json.loads(prev.read_text())} if prev.exists() else {}
old.update({r['task']: r for r in results})
prev.write_text(json.dumps(list(old.values()), indent=2))
print('BATCH_COMPLETE', flush=True)
