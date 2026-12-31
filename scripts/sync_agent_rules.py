#!/usr/bin/env python3
"""Sync and validate Claude Code (.claude/rules/) and Antigravity (.agents/rules/) rules.

Usage:
  python3 -I scripts/sync_agent_rules.py          # write .agents/rules/*.md from .claude/rules/*.md
  python3 -I scripts/sync_agent_rules.py --check  # CI gate: verify byte caps, globs, and sync
"""
from __future__ import annotations

import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLAUDE_MD = ROOT / "CLAUDE.md"
AGENTS_MD = ROOT / "AGENTS.md"
CLAUDE_RULES = ROOT / ".claude" / "rules"
AGENT_RULES = ROOT / ".agents" / "rules"
# Antigravity truncates rule/AGENTS.md files past decimal 24,000 bytes.
MAX_RULE_BYTES = 24_000


def expand_braces(glob: str) -> list[str]:
    m = re.search(r"\{([^{}]+)\}", glob)
    if not m:
        return [glob]
    head, tail = glob[: m.start()], glob[m.end() :]
    out: list[str] = []
    for alt in m.group(1).split(","):
        out.extend(expand_braces(head + alt.strip() + tail))
    return out


def glob_to_regex(glob: str) -> re.Pattern[str]:
    out: list[str] = ["^"]
    i = 0
    n = len(glob)
    while i < n:
        c = glob[i]
        if c == "*" and i + 1 < n and glob[i + 1] == "*":
            if i + 2 < n and glob[i + 2] == "/":
                out.append("(?:.*/)?")
                i += 3
            else:
                out.append(".*")
                i += 2
        elif c == "*":
            out.append("[^/]*")
            i += 1
        elif c == "?":
            out.append("[^/]")
            i += 1
        else:
            out.append(re.escape(c))
            i += 1
    out.append("$")
    return re.compile("".join(out))


def parse_claude_rule(text: str, label: str) -> tuple[list[str], str]:
    m = re.match(r"^---\n([\s\S]*?)\n---\n?([\s\S]*)$", text)
    if not m:
        raise ValueError(f"{label}: missing YAML frontmatter")
    fm_lines = m.group(1).splitlines()
    start = next((idx for idx, line in enumerate(fm_lines) if re.match(r"^paths:\s*(#.*)?$", line)), -1)
    if start == -1:
        raise ValueError(f"{label}: frontmatter missing block-list `paths:`")
    paths: list[str] = []
    for line in fm_lines[start + 1 :]:
        item = re.match(r"^\s+-\s+(.*)$", line)
        if not item:
            break
        val = re.sub(r"\s+#.*$", "", item.group(1)).strip()
        if len(val) >= 2 and val[0] == val[-1] and val[0] in ("'", '"'):
            val = val[1:-1]
        if val:
            paths.append(val)
    if not paths:
        raise ValueError(f"{label}: `paths:` list is empty")
    return paths, m.group(2).lstrip("\n")


def to_antigravity_globs(paths: list[str]) -> str:
    seen: list[str] = []
    for p in paths:
        for g in expand_braces(p):
            clean = g.lstrip("/")
            ag = clean if clean.startswith("**/") else f"**/{clean}"
            if ag not in seen:
                seen.append(ag)
    return ", ".join(seen)


def git_tracked_files() -> list[str]:
    proc = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"],
        cwd=ROOT,
        capture_output=True,
        check=True,
    )
    return [f for f in proc.stdout.decode("utf-8").split("\0") if f]


def build_expected() -> tuple[dict[str, str], list[str]]:
    failures: list[str] = []
    expected: dict[str, str] = {}
    if not CLAUDE_RULES.is_dir():
        failures.append(".claude/rules/ directory is missing")
        return expected, failures

    files = git_tracked_files()
    for path in sorted(CLAUDE_RULES.glob("*.md")):
        raw = path.read_text(encoding="utf-8")
        raw_bytes = len(raw.encode("utf-8"))
        if raw_bytes >= MAX_RULE_BYTES:
            failures.append(f".claude/rules/{path.name} is {raw_bytes} bytes (max {MAX_RULE_BYTES - 1})")
        try:
            globs, body = parse_claude_rule(raw, f".claude/rules/{path.name}")
        except ValueError as exc:
            failures.append(str(exc))
            continue
        for g in globs:
            matched = any(glob_to_regex(exp).match(f) for exp in expand_braces(g) for f in files)
            if not matched:
                failures.append(f".claude/rules/{path.name}: glob matches no file: {g}")
        ag_globs = to_antigravity_globs(globs)
        ag_text = f'---\ntrigger: glob\nglobs: "{ag_globs}"\n---\n\n{body}'
        ag_bytes = len(ag_text.encode("utf-8"))
        if ag_bytes >= MAX_RULE_BYTES:
            failures.append(f".agents/rules/{path.name} is {ag_bytes} bytes (max {MAX_RULE_BYTES - 1})")
        expected[path.name] = ag_text

    return expected, failures


def main() -> int:
    check_only = "--check" in sys.argv[1:]
    expected, failures = build_expected()

    if not CLAUDE_MD.is_file():
        failures.append("CLAUDE.md is missing")
    else:
        root_bytes = len(CLAUDE_MD.read_bytes())
        if root_bytes >= MAX_RULE_BYTES:
            failures.append(f"CLAUDE.md is {root_bytes} bytes (max {MAX_RULE_BYTES - 1})")

    if not AGENTS_MD.is_symlink() or os.readlink(AGENTS_MD) != "CLAUDE.md":
        failures.append("AGENTS.md must be a relative symlink to CLAUDE.md")

    if not check_only:
        if failures:
            for f in failures:
                print(f"FAIL {f}", file=sys.stderr)
            return 1
        AGENT_RULES.mkdir(parents=True, exist_ok=True)
        for existing in AGENT_RULES.glob("*.md"):
            if existing.name not in expected:
                existing.unlink()
        for name, content in expected.items():
            (AGENT_RULES / name).write_text(content, encoding="utf-8")
        print(f"synced {len(expected)} Antigravity rule files into .agents/rules/")
        return 0

    if not AGENT_RULES.is_dir():
        failures.append(".agents/rules/ missing — run: python3 -I scripts/sync_agent_rules.py")
    else:
        actual_names = {p.name for p in AGENT_RULES.glob("*.md")}
        for name, exp_text in expected.items():
            if name not in actual_names:
                failures.append(f".agents/rules/{name} missing — run scripts/sync_agent_rules.py")
            elif (AGENT_RULES / name).read_text(encoding="utf-8") != exp_text:
                failures.append(f".agents/rules/{name} out of sync with .claude/rules/{name}")
        for extra in sorted(actual_names - set(expected)):
            failures.append(f".agents/rules/{extra} has no source in .claude/rules/")

    if failures:
        for f in failures:
            print(f"FAIL {f}", file=sys.stderr)
        return 1

    print(
        f"ok: CLAUDE.md {len(CLAUDE_MD.read_bytes())} B, "
        f"{len(expected)} rule files synced and under {MAX_RULE_BYTES} B"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
