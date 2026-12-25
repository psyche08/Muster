"""Round reports and where they are published.

Every round writes Markdown and JSON under <state>/reports/<review>/.
With "github" in review.publish, the round's report is also posted as a
comment on the PR through the `gh` CLI (the project needs a `github`
owner/name). Posting is opt-in because it speaks for you on the PR.

Reports are redacted before they are written or posted: a reviewer that
reads untrusted code could be talked into quoting a secret it can read.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
from pathlib import Path
from typing import Any

from . import meter
from .budget import BudgetStatus
from .config import Config
from .context import ProjectScope
from .sandbox import RunResult
from .verify import parse_note
from .workspace import slug

SEVERITY_ORDER = {"blocker": 0, "major": 1, "minor": 2, "nit": 3}
VERDICT_LABEL = {"approve": "Approve", "comment": "Comment", "request_changes": "Request changes"}
CHECK_LABEL = {"confirmed": "Reproduced", "unverified": "Not reproduced"}
# Environment variables whose values must never appear in a report.
SECRET_ENV = re.compile(r"(KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL)", re.I)
PRIVATE_KEY = re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----", re.S)


def redact(text: str, environ: dict[str, str] | None = None) -> str:
    """Remove private keys and the values of this process's secret variables,
    and show the home directory as ~: a report can be posted on a public PR,
    and absolute paths would name the account."""
    env = os.environ if environ is None else environ
    text = PRIVATE_KEY.sub("[redacted private key]", text)
    for name, value in env.items():
        if SECRET_ENV.search(name) and len(value) >= 12 and value in text:
            text = text.replace(value, f"[redacted {name}]")
    home = env.get("HOME", "")
    if len(home) > 1:
        text = re.sub(re.escape(home) + r"(?![\w.-])", "~", text)
    return text


def render_markdown(*, key: str, round_no: int, output: dict[str, Any], findings: list[Any],
                    scopes: dict[str, ProjectScope], runs: list[RunResult], reconcile: dict[str, Any],
                    cost_usd: float, budget: BudgetStatus, requirement: Any = None) -> str:
    out: list[str] = []
    w = out.append
    w(f"## Code review: {key}, round {round_no}")
    w(f"**Verdict: {VERDICT_LABEL.get(output['verdict'], output['verdict'])}**")
    if requirement is not None:
        w(f"Requirement **{requirement['id']}**: {requirement['title']}")
    reviewed = [f"{p}#{s.pr} @ `{s.head_sha[:10]}`" for p, s in scopes.items() if s.role == "primary"]
    context = [f"{p}#{s.pr}" if s.pr else f"{p} (default branch)" for p, s in scopes.items() if s.role != "primary"]
    w(f"Reviewed: {', '.join(reviewed)}" + (f"; context: {', '.join(context)}" if context else "") + "\n")
    w(output.get("summary", "").strip() + "\n")
    for note in (output.get("_panel") or {}).get("notes", []):
        w(f"> {note}\n")

    design = output.get("design") or {}
    if design.get("applies"):
        w(f"### Design: {design.get('verdict')}")
        w(design.get("approach", "").strip())
        for alt in design.get("alternatives", []):
            w(f"- Alternative: {alt['option']} - {alt['tradeoff']}")
        if design.get("rationale"):
            w(f"\n{design['rationale'].strip()}")
        w("")

    open_rows = [f for f in findings if f["status"] in ("open", "acknowledged")]
    open_rows.sort(key=lambda f: (SEVERITY_ORDER.get(f["severity"], 9), f["project"], f["file"], f["line"] or 0))
    if open_rows:
        w("### Open findings")
        for f in open_rows:
            loc = f"{f['project']}/{f['file']}" + (f":{f['line']}" if f["line"] else "")
            new = " (new)" if f["first_round"] == round_no else ""
            source = f" · {f['provenance']}" if f["provenance"] else ""
            w(f"- **{f['severity']}** `{f['id']}` {f['title']} - `{loc}`{new}{source}")
            if f["detail"]:
                w(f"  {_indent(f['detail'])}")
            if f["suggestion"]:
                w(f"  Suggestion: {_indent(f['suggestion'])}")
            quoted = parse_note(f["evidence"]) or {}
            for c in quoted.get("citations", []):
                w(f"  Code: `{c['file']}:{c['line']}`" + (" (base)" if c.get("base") else ""))
                w("  " + _indent(_fence(c["quote"])))
            if quoted.get("note"):
                w(f"  _{_indent(quoted['note'])}_")
            check = parse_note(f["verification"])
            if check:
                w(f"  {CHECK_LABEL.get(check.get('verdict', ''), 'Checked')}: {_indent(check.get('evidence', ''))}")
                if check.get("reproduction"):
                    w("  <details><summary>Reproduction</summary>\n")
                    w("  " + _indent(_fence(check["reproduction"])))
                    w("  </details>")
        w("")
    resolved_now = [f for f in findings if f["status"] == "resolved" and f["last_round"] == round_no]
    if resolved_now:
        w("### Resolved this round")
        for f in resolved_now:
            w(f"- `{f['id']}` {f['title']} - {f['resolution_note']}")
        w("")
    if reconcile.get("suppressed"):
        w(f"_{len(reconcile['suppressed'])} finding(s) were not repeated because a reviewer dismissed them._\n")
    dropped = (output.get("_panel") or {}).get("dropped", [])
    if dropped:
        w("<details><summary>Dropped after checking</summary>\n")
        for d in dropped:
            by = "a reproduction check" if d["refuted_by"] == "verification" else d["refuted_by"]
            w(f"- {d['title']} (`{d['project']}/{d['file']}`) - refuted by {by}: {_indent(d['evidence'])}")
        w("\n</details>\n")

    cross = output.get("cross_project") or []
    if cross:
        w("### Cross-project contracts")
        for c in cross:
            w(f"- **{c['risk']}** {c['from_project']} → {c['to_project']}: {c['contract']} - {c['detail']}")
        w("")

    checks = output.get("checks") or []
    if checks or runs:
        w("### Build and test checks")
        for c in checks:
            w(f"- {c['status']}: `{c['target']}` `{c['command']}` - {c['summary']}")
        for r in runs:
            state = "timed out" if r.timed_out else ("passed" if r.passed else f"failed ({r.exit_code})")
            w(f"  - sandbox {r.label}: {state} in {r.duration_s:.0f}s")
        w("")

    coverage = output.get("_coverage") or {}
    if coverage.get("files"):
        out += _coverage_lines(coverage)

    used = meter.line(output.get("_usage") or [])
    if used:
        w(f"<sub>{used}</sub>")
        w("")
    w(f"<sub>Round cost ≈ ${cost_usd:.2f} (SDK estimate). Cycle {budget.cycle_start:%Y-%m-%d}: "
      f"${budget.spent_usd:.2f} of ${budget.limit_usd:.2f} used. "
      f"Reply `/review` to request another round; dismiss a finding with "
      f"`review-agent emit review.feedback`.</sub>")
    return "\n".join(out) + "\n"


def _coverage_lines(c: dict[str, Any]) -> list[str]:
    total, missed, unwatched = c["files"], c.get("missed", []), c.get("unwatched", [])
    lines = []
    if not c.get("observed"):
        lines.append(f"<sub>Files opened: not recorded for this round ({total} in scope).</sub>")
    elif missed:
        who = "a reviewer whose tool calls are recorded" if unwatched else "any reviewer"
        lines += ["<details><summary>" + f"{len(missed)} of {total} files in scope were not opened by {who}"
                  + "</summary>\n", *(f"- `{f}`" for f in missed), "\n</details>\n"]
    else:
        caught = len(c.get("caught_up", []))
        lines.append(f"<sub>All {total} files in scope were opened"
                     + (f", {caught} of them in a catch-up turn" if caught else "") + ".</sub>")
    if unwatched:
        lines.append("<sub>Claude ran in a desktop session, whose record of file reads could not be found.</sub>")
    if c.get("excluded"):
        lines.append(f"<sub>Not expected to be read (lock files, images, binaries): {len(c['excluded'])}.</sub>")
    return [*lines, ""]


def _indent(text: str) -> str:
    return text.strip().replace("\n", "\n  ")


def _fence(text: str) -> str:
    ticks = "`" * max(3, max((len(run) for run in re.findall(r"`+", text)), default=0) + 1)
    return f"{ticks}text\n{text.strip()}\n{ticks}"


def limit_text(*, head: str, limit: int, findings: list[Any]) -> str:
    """The comment that says a PR gets no more automatic reviews."""
    text = (f"This PR has had {limit} automatic review rounds, which is the limit. Later commits are not reviewed "
            f"automatically; please ask a person to review them. The last reviewed commit is {head[:12]}.")
    if findings:
        text += "\n\nStill open after that review:\n" + "\n".join(
            f"- [{f['severity']}] {f['title'].strip()}" + (f" (`{f['file']}`)" if f["file"] else "") for f in findings)
    return redact(text)


class Publisher:
    def __init__(self, cfg: Config) -> None:
        self.cfg = cfg
        self.reports = cfg.state_dir / "reports"

    def publish(self, *, key: str, round_no: int, markdown: str, output: dict[str, Any],
                scopes: dict[str, ProjectScope]) -> dict[str, Any]:
        published: dict[str, Any] = {}
        directory = self.reports / slug(key)
        directory.mkdir(parents=True, exist_ok=True)
        markdown = redact(markdown)
        md = directory / f"round-{round_no}.md"
        md.write_text(markdown)
        (directory / f"round-{round_no}.json").write_text(redact(json.dumps(output, indent=2, default=str)))
        published["file"] = str(md)
        if "github" in self.cfg.review.publish:
            posted = []
            for project, scope in scopes.items():
                repo = self.cfg.projects[project].github
                if not repo:
                    continue
                posted.append(self.post_github(repo, scope.pr, markdown))
            published["github"] = posted
        return published

    def post_github(self, repo: str, pr: int, body: str) -> dict[str, Any]:
        proc = subprocess.run(
            ["gh", "api", "--method", "POST", f"repos/{repo}/issues/{pr}/comments", "--input", "-"],
            input=json.dumps({"body": body}), capture_output=True, text=True, timeout=60,
        )
        if proc.returncode != 0:
            return {"repo": repo, "pr": pr, "ok": False, "error": proc.stderr.strip()[-500:]}
        try:
            url = json.loads(proc.stdout).get("html_url")
        except json.JSONDecodeError:
            url = None
        return {"repo": repo, "pr": pr, "ok": True, "url": url}


def report_dir(cfg: Config, key: str) -> Path:
    return cfg.state_dir / "reports" / slug(key)
