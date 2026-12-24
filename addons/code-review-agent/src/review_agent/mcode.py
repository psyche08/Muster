"""Pull requests on MCode, the code host Tusk Server watches.

A PR event names an MCode repository with {"project": "mcode", "repo":
"<project>/<repo>"}. The first time a repository is seen, and only if it
matches one of mcode.repos, it becomes a project named mc-<project>-<repo>,
cloned from mcode.git_url with PR heads at refs/pull-requests/<N>/from. The
name and repository are kept in the database's meta table, so a later process
knows the project again.

Everything else goes through Tusk Server's `tusk-mcode` command, signed in as
you: `view` gives the PR's title, author, branches and head; `list` its
comments; `post` the round's new findings as line comments (待解决问题,
tagged 【AI 审查·阻塞/建议/文档】); `resolve` the AI's own comments whose
findings a later round found fixed; `comment` and `approve` approve someone
else's PR that leaves no blocker or major finding open. Every one of them
checks the PR is still open and at the head reviewed, and none is retried.
"""

from __future__ import annotations

import fnmatch
import hashlib
import json
import logging
import re
import subprocess
import tempfile
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .config import PROJECT_NAME, Config, ProjectConfig
from .store import Store

log = logging.getLogger(__name__)

MCODE_PROJECT = "mcode"            # the project name events use for any MCode repository
REPO = re.compile(r"^[A-Za-z0-9][\w.-]*/[A-Za-z0-9][\w.-]*$")
META_PREFIX = "mcode.project."     # mcode.project.<name> = <project>/<repo>
COMMENT_PREFIX = "mcode.comment."  # mcode.comment.<finding id> = MCode comment id
SEVERITY_RANK = {"blocker": 0, "major": 1, "minor": 2, "nit": 3}
BLOCKING = ("blocker", "major")
APPROVE_TEXT = "通过"

MCODE_NOTES = """\
This PR is on MCode, the company's code host; its author and other
reviewers read Chinese. Do not ask for ADRs or design documents: a PR
without one, or one that leaves something out, is not a finding. Do not
report pure style."""


class McodeError(RuntimeError):
    pass


PR_LINK = re.compile(r"/repo-detail/([A-Za-z0-9][\w.-]*/[A-Za-z0-9][\w.-]*)/pr/(\d+)")
NEW_COMMIT = re.compile(r"\[新commit\]\s*([0-9a-f]{7,40})")
COMMENT_ID = re.compile(r"[?&]commentId=(\d+)")
# First lines of the notices about comments: a reply to a comment, a comment
# on a PR, an issue (待解决问题) opened or its state changed.
THREAD_NOTICES = ("回复了您的评论", "评论了您的pull request", "评论了您的draft pull request", "创建了待解决问题",
                  "更新了待解决问题", "评论了pull request", "评论了draft pull request", "pull request上的评论")
THREAD_PREFIX = "mcode.thread."  # mcode.thread.<root comment id> = what was last handled
# Tusk Server's own notice: the AI review left issues on the owner's PR.
OWN_ISSUES = "AI 审查在您的Pull request上提了"
ISSUE_LINE = re.compile(r"^\[问题 \d+\]\s*commentId=(\d+)", re.M)
FIX_PREFIX = "mcode.fix."  # mcode.fix.<root comment id> = head and newest reply last handled


def parse_notice(text: str) -> tuple[str, dict[str, Any]] | None:
    """The event for a notice of the Code代码仓库 account, as Tusk Server passes
    it on: a PR created (pr.opened) or its source branch updated
    (pr.synchronize), with the PR from its link and the head from 新commit;
    or a comment, reply or issue on a PR (pr.thread), with the comment from
    the link's commentId; or Tusk Server's summary of the AI review's issues
    on the owner's PR (pr.fix), with their commentIds. None for any other
    notice."""
    lines = [line.strip() for line in text.strip().splitlines() if line.strip()]
    if not lines:
        return None
    first = lines[0].lstrip("📨").strip()
    first = first.removeprefix("Tusk补发：").removeprefix("Tusk补发:").strip()
    lowered = first.lower()
    if OWN_ISSUES.lower() in lowered:
        link = PR_LINK.search(text)
        if not link:
            return None
        return "pr.fix", {"project": MCODE_PROJECT, "repo": link.group(1), "pr": int(link.group(2)),
                          "comments": [int(c) for c in ISSUE_LINE.findall(text)], "notice": first[:200]}
    if any(kind in lowered for kind in THREAD_NOTICES):
        link = PR_LINK.search(text)
        if not link:
            return None
        payload = {"project": MCODE_PROJECT, "repo": link.group(1), "pr": int(link.group(2)),
                   "notice": first[:200]}
        comment = COMMENT_ID.search(text)
        if comment:
            payload["comment"] = int(comment.group(1))
        return "pr.thread", payload
    if "源分支已更新" in first:
        type_ = "pr.synchronize"
    elif "pull request" in lowered and ("创建了" in first or "已创建" in first):
        type_ = "pr.opened"
    else:
        return None
    link = PR_LINK.search(text)
    if not link:
        return None
    payload: dict[str, Any] = {"project": MCODE_PROJECT, "repo": link.group(1), "pr": int(link.group(2))}
    head = NEW_COMMIT.search(text)
    if head:
        payload["head_sha"] = head.group(1)
    return type_, payload


def project_name(repo: str) -> str:
    base = "mc-" + re.sub(r"[^a-z0-9_-]+", "-", repo.lower()).strip("-")
    if len(base) <= 40:
        return base
    digest = hashlib.sha1(repo.encode()).hexdigest()[:6]
    return f"{base[:33].rstrip('-')}-{digest}"


def allowed(cfg: Config, repo: str) -> bool:
    return bool(REPO.match(repo)) and any(fnmatch.fnmatchcase(repo, pattern) for pattern in cfg.mcode.repos)


def project_config(cfg: Config, name: str, repo: str) -> ProjectConfig:
    notes = MCODE_NOTES + (f"\n\n{cfg.mcode.review_notes.strip()}" if cfg.mcode.review_notes.strip() else "")
    return ProjectConfig(
        name=name, repo=cfg.mcode.git_url.format(repo=repo), default_branch="master",
        pr_ref="refs/pull-requests/{pr}/from", language=cfg.mcode.language, mcode=repo, review_notes=notes,
    )


def register(cfg: Config, store: Store, repo: str) -> str:
    """The project for an MCode repository, made the first time it is seen."""
    if not allowed(cfg, repo):
        raise McodeError(f"MCode repository {repo!r} is not in mcode.repos {list(cfg.mcode.repos)}")
    name = project_name(repo)
    if not PROJECT_NAME.match(name):
        raise McodeError(f"cannot name a project for {repo!r}")
    known = store.get_meta(META_PREFIX + name)
    if known and known != repo:
        raise McodeError(f"project {name} is already {known}, not {repo}")
    if not known:
        store.set_meta(META_PREFIX + name, repo)
    if name not in cfg.projects:
        cfg.projects[name] = project_config(cfg, name, repo)
    return name


def restore(cfg: Config, store: Store, name: str) -> bool:
    """Make a project seen by an earlier process known again; False if it is not an MCode project."""
    repo = store.get_meta(META_PREFIX + name)
    if not repo or not allowed(cfg, repo):
        return False
    cfg.projects.setdefault(name, project_config(cfg, name, repo))
    return True


@dataclass
class Reply:
    code: int
    data: dict[str, Any]
    error: str = ""

    @property
    def ok(self) -> bool:
        return self.code == 0


class Client:
    """`tusk-mcode`: one call per command, JSON out, never retried."""

    def __init__(self, tool: str, *, timeout_s: int = 300) -> None:
        self.tool = tool
        self.timeout_s = timeout_s

    def call(self, *args: str) -> Reply:
        try:
            proc = subprocess.run([self.tool, *args], capture_output=True, text=True, timeout=self.timeout_s)
        except (OSError, subprocess.TimeoutExpired) as exc:
            return Reply(1, {}, f"{type(exc).__name__}: {exc}")
        try:
            data = json.loads(proc.stdout) if proc.stdout.strip() else {}
        except json.JSONDecodeError:
            data = {"output": proc.stdout.strip()[-1000:]}
        if not isinstance(data, dict):
            data = {"output": data}
        return Reply(proc.returncode, data, proc.stderr.strip()[-1000:])

    def _pr(self, repo: str, pr: int) -> list[str]:
        return ["--repo", repo, "--pr", str(pr)]

    def view(self, repo: str, pr: int) -> dict[str, Any]:
        reply = self.call("view", *self._pr(repo, pr))
        if not reply.ok:
            raise McodeError(f"tusk-mcode view {repo}#{pr} failed ({reply.code}): {reply.error or reply.data}")
        return reply.data

    def comments(self, repo: str, pr: int) -> dict[str, Any]:
        reply = self.call("list", *self._pr(repo, pr))
        if not reply.ok:
            raise McodeError(f"tusk-mcode list {repo}#{pr} failed ({reply.code}): {reply.error or reply.data}")
        return reply.data

    def thread(self, repo: str, pr: int, comment: int | None) -> Reply:
        """The thread of a comment, oldest first (code 3: the comment is gone);
        every comment of the PR without one."""
        extra = ["--comment", str(comment)] if comment else []
        return self.call("list", *self._pr(repo, pr), *extra)

    def reply(self, repo: str, pr: int, comment: int, text: str) -> Reply:
        return self.call("reply", *self._pr(repo, pr), "--comment", str(comment), "--text", text)

    def post(self, repo: str, pr: int, head: str, items: list[dict[str, Any]], *, max_items: int) -> Reply:
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as fh:
            json.dump(items, fh, ensure_ascii=False)
            path = fh.name
        try:
            return self.call("post", *self._pr(repo, pr), "--head", head, "--file", path, "--max", str(max_items))
        finally:
            Path(path).unlink(missing_ok=True)

    def comment(self, repo: str, pr: int, text: str) -> Reply:
        return self.call("comment", *self._pr(repo, pr), "--text", text)

    def approve(self, repo: str, pr: int, head: str) -> Reply:
        return self.call("approve", *self._pr(repo, pr), "--head", head)

    def resolve(self, repo: str, pr: int, comment_id: str) -> Reply:
        return self.call("resolve", *self._pr(repo, pr), "--comment", comment_id)


def pr_fields(view: dict[str, Any]) -> dict[str, Any]:
    """What the agent keeps about a PR, from `tusk-mcode view`."""
    author = view.get("author") or {}
    return {
        "title": view.get("title") or "",
        "body": view.get("description") or "",
        "author": author.get("mis") or author.get("name") or "",
        "base_ref": (view.get("toRef") or {}).get("branch") or None,
        "head_ref": (view.get("fromRef") or {}).get("branch") or None,
        "head_sha": (view.get("fromRef") or {}).get("commitId") or None,
    }


def source_repo(view: dict[str, Any]) -> str:
    """The repository the PR's source branch is in (a fork or the target)."""
    return str((view.get("fromRef") or {}).get("repo") or "")


def tag(finding: Any) -> str:
    if finding["category"] == "docs":
        return "文档"
    return "阻塞" if finding["severity"] in BLOCKING else "建议"


def _placed(finding: Any) -> str:
    """The place of a finding in a general comment, which has none of its own."""
    if not finding["file"]:
        return ""
    return f"`{finding['file']}" + (f":{finding['line']}" if finding["line"] else "") + "`\n"


def comment_text(finding: Any) -> str:
    parts = [f"【AI 审查·{tag(finding)}】{finding['title'].strip()}"]
    if finding["detail"].strip():
        parts.append(finding["detail"].strip())
    if finding["suggestion"].strip():
        parts.append(f"建议：{finding['suggestion'].strip()}")
    # Whole: a clipped finding leaves the author without the reason or the fix.
    return "\n".join(parts)


@dataclass
class McodeResult:
    posted: list[dict[str, Any]] = field(default_factory=list)
    skipped: list[dict[str, Any]] = field(default_factory=list)
    resolved: list[str] = field(default_factory=list)
    docs_comment: bool = False
    approved: str = ""          # approved | already | skipped: <why> | failed: <why>
    errors: list[str] = field(default_factory=list)

    def as_dict(self) -> dict[str, Any]:
        return {k: v for k, v in self.__dict__.items() if v not in ("", [], False)}


class McodePublisher:
    def __init__(self, cfg: Config, store: Store, client: Client | None = None) -> None:
        self.cfg = cfg
        self.store = store
        self.client = client or Client(cfg.mcode.tool, timeout_s=cfg.mcode.timeout_s)

    def publish(self, *, repo: str, pr: int, head: str, round_no: int, findings: list[Any],
                verdict: str) -> McodeResult:
        result = McodeResult()
        try:
            listing = self.client.comments(repo, pr)
        except McodeError as exc:
            result.errors.append(str(exc))
            return result
        if listing.get("state") not in (None, "OPEN") or (listing.get("head") and listing["head"] != head):
            result.errors.append(f"PR is {listing.get('state')} at {str(listing.get('head'))[:8]}, "
                                 f"not open at {head[:8]}: nothing posted")
            return result
        me = listing.get("me") or ""
        self._post(repo, pr, head, round_no, findings, result)
        self._resolve(repo, pr, round_no, findings, result)
        if self.cfg.mcode.approve:
            self._approve(repo, pr, head, me, findings, verdict, result)
        return result

    def limit_notice(self, repo: str, pr: int, *, head: str, limit: int, findings: list[Any]) -> tuple[bool, str]:
        """Say on the PR that it gets no more reviews: (it is there now, why not)."""
        first = f"【AI 审查】本 PR 已完成 {limit} 轮自动审查，达到上限。"
        try:
            listing = self.client.comments(repo, pr)
        except McodeError as exc:
            return False, str(exc)
        if listing.get("state") not in (None, "OPEN"):
            return False, f"PR is {listing['state']}"
        if any(c.get("author") == listing.get("me") and str(c.get("text") or "").startswith(first)
               for c in listing.get("comments") or []):
            return True, ""     # posted before, though the reply got lost
        text = first + f"之后的提交不再自动审查，请安排人工评审。最后审查的提交是 {head[:12]}。"
        if findings:
            text += "\n\n截至该提交仍未解决的问题：\n" + "\n".join(
                f"- 【{tag(f)}】{f['title'].strip()}" + (f"（`{f['file']}`）" if f["file"] else "") for f in findings)
        reply = self.client.comment(repo, pr, text)
        return reply.ok, "" if reply.ok else f"comment failed ({reply.code}): {reply.error}"

    def _post(self, repo: str, pr: int, head: str, round_no: int, findings: list[Any], result: McodeResult) -> None:
        floor = SEVERITY_RANK[self.cfg.mcode.min_severity]
        new = [f for f in findings if f["status"] == "open" and f["first_round"] == round_no
               and SEVERITY_RANK.get(f["severity"], 9) <= floor
               and not self.store.get_meta(COMMENT_PREFIX + f["id"])]
        new.sort(key=lambda f: (SEVERITY_RANK.get(f["severity"], 9), f["file"], f["line"] or 0))
        lined = [f for f in new if f["file"] and f["line"]]
        off_diff: list[Any] = []
        if lined:
            items = [{"path": f["file"], "line": f["line"], "text": comment_text(f)} for f in lined]
            reply = self.client.post(repo, pr, head, items, max_items=self.cfg.mcode.max_comments)
            if reply.code not in (0, 4):
                result.errors.append(f"post failed ({reply.code}): {reply.error or reply.data.get('error', '')}")
            if reply.code == 4:
                result.errors.append(f"post stopped: {reply.data.get('error', reply.error)}")
            # posted rows keep the order of the items; match them by place.
            waiting: dict[tuple[str, int], list[Any]] = {}
            for f in lined:
                waiting.setdefault((f["file"], int(f["line"])), []).append(f)
            for row in reply.data.get("posted") or []:
                queue = waiting.get((row.get("path"), int(row.get("line") or 0))) or []
                if queue and row.get("id") is not None:
                    f = queue.pop(0)
                    self.store.set_meta(COMMENT_PREFIX + f["id"], str(row["id"]))
                    result.posted.append({"finding": f["id"], "comment": str(row["id"]),
                                          "place": f"{f['file']}:{f['line']}"})
            result.skipped += [{"place": f"{r.get('path')}:{r.get('line')}", "reason": r.get("reason", "")}
                               for r in reply.data.get("skipped") or []]
            # A line outside the PR's diff cannot carry a comment; such a
            # finding goes into the general comment instead of being lost.
            for r in reply.data.get("skipped") or []:
                queue = waiting.get((r.get("path"), int(r.get("line") or 0))) or []
                if queue:
                    off_diff.append(queue.pop(0))
        unplaced = [f for f in new if f["category"] == "docs" and not (f["file"] and f["line"])] + off_diff
        # All of them, in one general comment.
        if unplaced:
            text = "\n\n".join(_placed(f) + comment_text(f) for f in unplaced)
            reply = self.client.comment(repo, pr, text)
            if reply.ok:
                result.docs_comment = True
                for f in unplaced:
                    self.store.set_meta(COMMENT_PREFIX + f["id"], str(reply.data.get("id", "general")))
            else:
                result.errors.append(f"docs comment failed ({reply.code}): {reply.error}")

    def _resolve(self, repo: str, pr: int, round_no: int, findings: list[Any], result: McodeResult) -> None:
        for f in findings:
            if f["status"] != "resolved" or f["last_round"] != round_no:
                continue
            comment_id = self.store.get_meta(COMMENT_PREFIX + f["id"])
            if not comment_id or not comment_id.isdigit():
                continue
            reply = self.client.resolve(repo, pr, comment_id)
            if reply.ok:
                result.resolved.append(comment_id)
                self.store.set_meta(COMMENT_PREFIX + f["id"], f"resolved:{comment_id}")
            else:
                result.errors.append(f"resolve {comment_id} failed ({reply.code}): {reply.error}")

    def _approve(self, repo: str, pr: int, head: str, me: str, findings: list[Any], verdict: str,
                 result: McodeResult) -> None:
        try:
            view = self.client.view(repo, pr)
        except McodeError as exc:
            result.approved = f"failed: {exc}"
            return
        author = (view.get("author") or {}).get("mis")
        mine = next((r for r in view.get("reviewers") or [] if r.get("mis") == me), None)
        blocking = [f for f in findings if f["status"] in ("open", "acknowledged") and f["severity"] in BLOCKING]
        if not me or author == me:
            return  # MCode does not let authors approve their own PRs
        why = ("not a reviewer" if mine is None else
               f"state {view.get('state')}" if view.get("state") != "OPEN" else
               "draft" if view.get("draft") else
               "head moved" if (view.get("fromRef") or {}).get("commitId") != head else
               f"{len(blocking)} blocking finding(s) open" if blocking else
               "verdict is request_changes" if verdict == "request_changes" else "")
        if why:
            result.approved = f"skipped: {why}"
            return
        if mine.get("approved") is True:
            result.approved = "already"
            return
        reply = self.client.comment(repo, pr, APPROVE_TEXT)
        if not reply.ok:
            result.approved = f"failed: comment ({reply.code}) {reply.error}"
            return
        reply = self.client.approve(repo, pr, head)
        result.approved = "approved" if reply.ok else f"failed: approve ({reply.code}) {reply.error or reply.data}"
