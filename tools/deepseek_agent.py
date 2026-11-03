#!/usr/bin/env python3
"""Run a project-scoped DeepSeek Harness worker; default to read-only."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

VERSION = "0.2.1-rc.5"
ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="allow workspace edits")
    parser.add_argument("--session-id", help="resume a session from this checkout")
    parser.add_argument("--check", action="store_true", help="validate composed configuration without a model call")
    parser.add_argument("task", nargs="?", help="task text; omit or use - to read stdin")
    args = parser.parse_args()
    candidates = list((Path.home() / ".npm/_npx").glob("*/node_modules/@deepseek-ai/dsh/package.json"))
    override = os.environ.get("IRON_DUNES_DSH_PACKAGE")
    if override:
        candidates = [Path(override) / "package.json"]
    package = next((p.parent for p in candidates if json.loads(p.read_text()).get("version") == VERSION), None)
    if package is None:
        parser.error(f"DeepSeek Harness {VERSION} not found; install that version or set IRON_DUNES_DSH_PACKAGE to its package directory")
    task = args.task
    if not args.check and (task is None or task == "-"):
        task = sys.stdin.read()
    if not args.check and not task.strip():
        parser.error("a nonempty task is required")
    runtime = ROOT / ".deepseek"
    profile = runtime / "profiles/iron-dunes"
    profile.mkdir(parents=True, exist_ok=True)
    (profile / "package.json").write_text(json.dumps({"name": "iron-dunes-agents", "private": True, "dsh": {"profile": {"bundles": ["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-headless"]}}}, indent=2) + "\n")
    (profile / "cordis.yml").write_text("[]\n")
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
    import tempfile
    with tempfile.NamedTemporaryFile(mode="w", suffix=".yml", dir=runtime) as overlay:
        overlay.write(patch)
        overlay.flush()
        env = dict(os.environ, DSH_HOME=str(runtime), DSH_PERMISSION_MODE="workspace-write" if args.write else "read-only")
        toolchain = ROOT / "target/agent-toolchain"
        if (toolchain / "cargo/bin/cargo").is_file():
            env.update(CARGO_HOME=str(toolchain / "cargo"), RUSTUP_HOME=str(toolchain / "rustup"))
            env["PATH"] = str(toolchain / "cargo/bin") + os.pathsep + env.get("PATH", "")
            env["CARGO_TARGET_DIR"] = str(ROOT / "target/codex")
        command = ["node", str(package / "lib/bin.js"), "--profile", "iron-dunes", "--patch", overlay.name]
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
        result = subprocess.run(command, cwd=ROOT, env=env, input=prompt, text=True)
        return result.returncode


if __name__ == "__main__":
    sys.exit(main())
