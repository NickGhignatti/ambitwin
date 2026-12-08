#!/usr/bin/env python3
"""Fail when a workflow names a job or file that does not exist, or when ci-gate.yml's filters clash.

ci-gate.yml builds its service jobs from .github/services.json, so no service is listed by
hand. What can still break is structural: a dangling `needs:`/`uses:` makes GitHub reject
the whole workflow before any job starts, and a filter named twice makes `changes` fail.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

import yaml

REGISTRY = Path(".github/services.json")
GATE = Path(".github/workflows/ci-gate.yml")
WORKFLOWS = Path(".github/workflows")
FILTER_ACTION = Path(".github/actions/filter-services/action.yml")


def duplicate_filter_keys() -> list[str]:
    """Duplicate keys in the filter file the action composes at runtime, which js-yaml
    rejects outright -- killing `changes` and skipping every job. Counted textually
    because PyYAML accepts duplicates and silently keeps the last.
    """
    lines: list[str] = []
    for service in json.loads(REGISTRY.read_text()):
        lines += [f"{service['key']}:", f'  - "{service["dir"]}/**"']

    steps = yaml.safe_load(GATE.read_text())["jobs"]["changes"]["steps"]
    extra = next(
        (
            step.get("with", {}).get("extra_filters", "")
            for step in steps
            if str(step.get("uses", "")).startswith("./.github/actions/filter-services")
        ),
        "",
    )
    lines += extra.splitlines()

    seen: dict[str, list[int]] = {}
    for number, line in enumerate(lines, 1):
        match = re.fullmatch(r"([A-Za-z0-9_.-]+):\s*", line)
        if match:
            seen.setdefault(match.group(1), []).append(number)

    return [
        f"filter '{key}' is declared twice (lines {', '.join(map(str, at))}) in the file "
        f"{FILTER_ACTION} composes — every {REGISTRY} key already becomes a filter of the "
        f"same name, so naming it in extra_filters too makes the whole file unparseable"
        for key, at in sorted(seen.items())
        if len(at) > 1
    ]


def dangling_needs() -> list[str]:
    """A `needs:` naming a job that does not exist makes GitHub reject the whole
    workflow before any job starts - the run fails in 0s with no logs, and every
    check inside that file (including this one) never executes. Renaming a service
    is how it happens, so the check has to run outside CI too."""
    problems: list[str] = []
    for workflow in sorted(WORKFLOWS.glob("*.yml")):
        try:
            doc = yaml.safe_load(workflow.read_text()) or {}
        except yaml.YAMLError as error:
            problems.append(f"{workflow} is not valid YAML: {error}")
            continue
        jobs = doc.get("jobs") or {}
        for name, job in jobs.items():
            needs = job.get("needs") or []
            if isinstance(needs, str):
                needs = [needs]
            problems += [
                f"{workflow} job '{name}' needs '{need}', which is not a job in that file"
                for need in needs
                if need not in jobs
            ]
            uses = job.get("uses")
            if isinstance(uses, str) and uses.startswith("./") and not Path(uses[2:]).exists():
                problems.append(f"{workflow} job '{name}' uses '{uses}', which does not exist")
    return problems


def main() -> int:
    problems: list[str] = dangling_needs() + duplicate_filter_keys()

    for problem in problems:
        print(f"::error::{problem}", file=sys.stderr)
    if problems:
        print(f"\n{len(problems)} problem(s) in {WORKFLOWS}.", file=sys.stderr)
        return 1

    workflows = len(list(WORKFLOWS.glob("*.yml")))
    print(f"ok: {workflows} workflows have no dangling needs/uses and no duplicate filters")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
