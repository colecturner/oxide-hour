#!/usr/bin/env python3
"""Run a project-scoped DeepSeek Harness worker; default to read-only."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

VERSION = "0.2.1-rc.5"
ROOT = Path(__file__).resolve().parents[1]
PROFILE_PACKAGE = json.dumps(
    {
        "name": "iron-dunes-agents",
        "private": True,
        "dsh": {"profile": {"bundles": ["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-headless"]}},
    },
    indent=2,
) + "\n"
PROFILE_CORDIS = "[]\n"
CLEANUP_GRACE_SECONDS = 2.0


class _Terminated(Exception):
    """Raised from a termination signal so the child process can be reaped."""

    def __init__(self, signum):
        super().__init__(f"terminated by signal {signum}")
        self.signum = signum


def _positive_seconds(value):
    try:
        seconds = float(value)
    except ValueError:
        raise argparse.ArgumentTypeError("must be a number of seconds")
    if not (seconds > 0 and seconds != float("inf")):
        raise argparse.ArgumentTypeError("must be a finite number of seconds greater than zero")
    return seconds


def _write_if_changed(path, content):
    """Atomically install shared profile content unless it is already current."""
    try:
        if path.read_text(encoding="utf-8") == content:
            return
    except FileNotFoundError:
        pass
    descriptor, temporary = tempfile.mkstemp(prefix=f".{path.name}.", dir=path.parent)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
            handle.write(content)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
    except BaseException:
        try:
            os.unlink(temporary)
        except FileNotFoundError:
            pass
        raise


def _group_alive(pgid):
    """Return whether any process remains in a POSIX process group."""
    try:
        os.killpg(pgid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def _terminate_posix(process):
    """Stop a POSIX process group, escalating even if its leader exits first."""
    # _run starts the worker in a new session, so its pid is the group id and
    # stays valid for descendants after the leader itself has been reaped.
    pgid = process.pid
    try:
        os.killpg(pgid, signal.SIGTERM)
    except ProcessLookupError:
        process.poll()
        return
    deadline = time.monotonic() + CLEANUP_GRACE_SECONDS
    while True:
        # Reap an exited leader so its zombie does not keep the group visible.
        process.poll()
        if not _group_alive(pgid):
            return
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        time.sleep(min(0.02, remaining))
    try:
        os.killpg(pgid, signal.SIGKILL)
    except ProcessLookupError:
        process.poll()
        return
    process.wait()
    # SIGKILL is delivered immediately; allow a brief, bounded window for
    # orphaned descendants to be reaped before returning to the caller.
    deadline = time.monotonic() + CLEANUP_GRACE_SECONDS
    while _group_alive(pgid):
        if time.monotonic() >= deadline:
            break
        time.sleep(0.01)


def _terminate(process):
    """Stop the worker and its process group without leaving descendants behind."""
    if os.name == "posix":
        _terminate_posix(process)
        return
    if process.poll() is not None:
        return
    try:
        process.terminate()
    except ProcessLookupError:
        return
    try:
        process.wait(timeout=CLEANUP_GRACE_SECONDS)
        return
    except subprocess.TimeoutExpired:
        pass
    try:
        process.kill()
    except ProcessLookupError:
        return
    process.wait()


def _run(command, env, prompt, timeout):
    options = {}
    if os.name == "posix":
        # A separate session makes the worker the leader of a process group,
        # so descendants spawned by the harness are cleaned up with it.
        options["start_new_session"] = True
    else:
        options["creationflags"] = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0)
    process = subprocess.Popen(
        command,
        cwd=ROOT,
        env=env,
        stdin=subprocess.PIPE if prompt is not None else None,
        text=True,
        **options,
    )
    previous_handlers = {}

    def terminate(signum, _frame):
        raise _Terminated(signum)

    if os.name == "posix":
        for signum in (signal.SIGINT, signal.SIGTERM, getattr(signal, "SIGHUP", None)):
            if signum is not None:
                previous_handlers[signum] = signal.signal(signum, terminate)
    try:
        try:
            process.communicate(input=prompt, timeout=timeout)
            return process.returncode
        except subprocess.TimeoutExpired:
            print(f"worker timed out after {timeout:g}s; terminating", file=sys.stderr)
            _terminate(process)
            return 124
        except KeyboardInterrupt:
            print("worker interrupted; terminating", file=sys.stderr)
            _terminate(process)
            return 130
        except _Terminated as exc:
            print(f"worker terminated by signal {exc.signum}; terminating", file=sys.stderr)
            _terminate(process)
            return 128 + exc.signum
    finally:
        # Always attempt group cleanup: the leader may already have exited
        # while descendants that ignore SIGTERM are still running.
        _terminate(process)
        for signum, handler in previous_handlers.items():
            signal.signal(signum, handler)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="allow workspace edits")
    parser.add_argument("--session-id", help="resume a session from this checkout")
    parser.add_argument("--check", action="store_true", help="validate composed configuration without a model call")
    parser.add_argument("--timeout", type=_positive_seconds, metavar="SECONDS", help="stop the worker after this many seconds")
    parser.add_argument("--task-file", metavar="PATH", help="read the task from PATH instead of a positional argument")
    parser.add_argument("task", nargs="?", help="task text; omit or use - to read stdin")
    args = parser.parse_args()
    if args.task is not None and args.task_file is not None:
        parser.error("a positional task and --task-file are mutually exclusive")
    if args.task_file is not None:
        try:
            task = Path(args.task_file).read_text(encoding="utf-8")
        except OSError as exc:
            parser.error(f"cannot read task file {args.task_file}: {exc}")
    else:
        task = args.task
    candidates = list((Path.home() / ".npm/_npx").glob("*/node_modules/@deepseek-ai/dsh/package.json"))
    override = os.environ.get("IRON_DUNES_DSH_PACKAGE")
    if override:
        candidates = [Path(override) / "package.json"]
    package = next((p.parent for p in candidates if json.loads(p.read_text()).get("version") == VERSION), None)
    if package is None:
        parser.error(f"DeepSeek Harness {VERSION} not found; install that version or set IRON_DUNES_DSH_PACKAGE to its package directory")
    if not args.check and (task is None or task == "-"):
        task = sys.stdin.read()
    if not args.check and not task.strip():
        parser.error("a nonempty task is required")
    runtime = ROOT / ".deepseek"
    runtime.mkdir(parents=True, exist_ok=True)
    profile = runtime / "profiles/iron-dunes"
    profile.mkdir(parents=True, exist_ok=True)
    # Multiple workers may start together: atomic, content-stable writes keep
    # readers from observing partial files and avoid needless rewrites.
    _write_if_changed(profile / "package.json", PROFILE_PACKAGE)
    _write_if_changed(profile / "cordis.yml", PROFILE_CORDIS)
    credentials = Path.home() / ".dsh/.credentials.yaml"
    if not credentials.is_file():
        parser.error("Sign in to DeepSeek Harness first; the saved account credentials are missing")
    # Reference the existing account store; never copy secrets into the repository.
    patch = f"""- id: credentials
  disabled: false
  config:
    path: {json.dumps(str(credentials))}
- id: authorization
  disabled: false
- id: deepseek-account
  disabled: false
- id: agent-default-model
  config:
    provider: deepseek-account
    model: deepseek-flash
    reasoningEffort: high
- id: sandbox-policy
  config:
    mode: {'workspace-write' if args.write else 'read-only'}
    workspaceRoot: {json.dumps(str(ROOT))}
"""
    # Invocation-specific overlays allow simultaneous read and write workers.
    descriptor, overlay_name = tempfile.mkstemp(prefix="overlay-", suffix=".yml", dir=runtime)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as overlay:
            overlay.write(patch)
        env = dict(os.environ, DSH_HOME=str(runtime), DSH_PERMISSION_MODE="workspace-write" if args.write else "read-only")
        toolchain = ROOT / "target/agent-toolchain"
        if (toolchain / "cargo/bin/cargo").is_file():
            env.update(CARGO_HOME=str(toolchain / "cargo"), RUSTUP_HOME=str(toolchain / "rustup"))
            env["PATH"] = str(toolchain / "cargo/bin") + os.pathsep + env.get("PATH", "")
            env["CARGO_TARGET_DIR"] = str(ROOT / "target/codex")
        command = ["node", str(package / "lib/bin.js"), "--profile", "iron-dunes", "--patch", overlay_name]
        if args.check:
            command.append("--dump-config")
        else:
            command.append("--json")
            if args.session_id:
                command.extend(["--session-id", args.session_id])
            command.append("-")
        prompt = None if args.check else (
            "You are a DeepSeek worker supervised by Codex for Iron Dunes only. "
            "Read AGENTS.md and docs/DEEPSEEK_AGENTS.md first. Preserve existing uncommitted work. "
            "Do not commit, push, or modify other projects. "
            + ("Edit only files explicitly assigned in this task. " if args.write else "This is a read-only task; do not edit files. ")
            + "\n\n" + task
        )
        return _run(command, env, prompt, args.timeout)
    finally:
        try:
            os.unlink(overlay_name)
        except FileNotFoundError:
            pass


if __name__ == "__main__":
    sys.exit(main())
