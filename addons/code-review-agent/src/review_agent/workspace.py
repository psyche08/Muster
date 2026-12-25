"""Git mirrors and per-review worktrees.

Every project has one bare mirror under <state>/mirrors. Each review gets a
workspace directory, <state>/workspaces/<review slug>/, holding one detached
worktree per project in scope. The same directory is reused across rounds,
so the agent session's working directory stays stable (sessions are keyed by
it) and incremental builds keep their ignored outputs.
"""

from __future__ import annotations

import re
import shutil
import subprocess
from dataclasses import dataclass, field
from pathlib import Path

from .config import ProjectConfig

SHA = re.compile(r"^[0-9a-f]{7,64}$")


class GitError(RuntimeError):
    pass


def git(*args: str, cwd: Path | None = None, git_dir: Path | None = None, timeout: int = 900,
        check: bool = True) -> str:
    cmd = ["git"]
    if git_dir is not None:
        cmd += ["--git-dir", str(git_dir)]
    cmd += list(args)
    proc = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=timeout)
    if check and proc.returncode != 0:
        raise GitError(f"{' '.join(cmd)} failed ({proc.returncode}): {proc.stderr.strip()[-2000:]}")
    return proc.stdout


def slug(key: str) -> str:
    return re.sub(r"[^A-Za-z0-9._-]+", "-", key).strip("-")[:120]


@dataclass(frozen=True)
class ChangeSet:
    project: str
    pr: int
    base_sha: str
    head_sha: str
    previous_head: str | None
    files: list[tuple[str, str]]             # (status, path) base..head
    incremental_files: list[tuple[str, str]] | None  # since previous_head, None = first round
    rewritten: bool                          # previous head is not an ancestor (force push / rebase)
    stat: str
    # Lines added and removed per file, base..head; 0 for a binary file.
    lines: dict[str, int] = field(default_factory=dict)

    @property
    def has_new_commits(self) -> bool:
        return self.previous_head != self.head_sha


class Workspaces:
    def __init__(self, state_dir: Path, projects: dict[str, ProjectConfig]) -> None:
        self.state_dir = state_dir
        self.projects = projects
        self.mirrors = state_dir / "mirrors"
        self.root = state_dir / "workspaces"

    def mirror(self, project: str) -> Path:
        return self.mirrors / f"{project}.git"

    def review_dir(self, review_key: str) -> Path:
        return self.root / slug(review_key)

    def ensure_mirror(self, project: str) -> Path:
        path = self.mirror(project)
        if not (path / "HEAD").exists():
            path.parent.mkdir(parents=True, exist_ok=True)
            git("clone", "--bare", "--quiet", self.projects[project].repo, str(path))
        return path

    def fetch(self, project: str, *, pr: int | None = None, head_ref: str | None = None) -> None:
        cfg = self.projects[project]
        mirror = self.ensure_mirror(project)
        refspecs = ["+refs/heads/*:refs/heads/*"]
        if pr is not None and cfg.fetch_pr_refs:
            refspecs.append(f"+{cfg.pr_ref.format(pr=pr)}:refs/review/pr/{pr}")
        try:
            git("fetch", "--quiet", "--prune", "origin", *refspecs, git_dir=mirror)
        except GitError:
            if pr is None or not cfg.fetch_pr_refs:
                raise
            # The host has no refs/pull/* (not GitHub-like): heads only.
            git("fetch", "--quiet", "--prune", "origin", refspecs[0], git_dir=mirror)
        if head_ref and head_ref.startswith("refs/") and not head_ref.startswith("refs/heads/"):
            git("fetch", "--quiet", "origin", f"+{head_ref}:{head_ref}", git_dir=mirror)

    def has_commit(self, project: str, sha: str) -> bool:
        out = subprocess.run(
            ["git", "--git-dir", str(self.mirror(project)), "cat-file", "-e", f"{sha}^{{commit}}"],
            capture_output=True,
        )
        return out.returncode == 0

    def resolve(self, project: str, ref: str) -> str:
        return git("rev-parse", "--verify", f"{ref}^{{commit}}", git_dir=self.mirror(project)).strip()

    def ensure_head(self, project: str, *, pr: int, head_sha: str | None, head_ref: str | None) -> str:
        """Fetch as needed and return the full head sha to review."""
        if head_sha and not SHA.match(head_sha):
            raise GitError(f"head_sha {head_sha!r} is not a commit id")
        if not (head_sha and self.has_commit(project, head_sha)):
            self.fetch(project, pr=pr, head_ref=head_ref)
        if head_sha:
            if not self.has_commit(project, head_sha):
                raise GitError(f"{project}: commit {head_sha} not found after fetch")
            return self.resolve(project, head_sha)
        branch = None
        if head_ref:
            branch = head_ref if head_ref.startswith("refs/") else f"refs/heads/{head_ref}"
        for ref in (f"refs/review/pr/{pr}", branch):
            if ref:
                try:
                    return self.resolve(project, ref)
                except GitError:
                    continue
        raise GitError(f"{project} PR #{pr}: no head_sha in the event and no fetchable head ref")

    def default_head(self, project: str) -> str:
        """Fetch and return the head of the project's default branch."""
        self.fetch(project)
        return self.resolve(project, f"refs/heads/{self.projects[project].default_branch}")

    def merge_base(self, project: str, base_ref: str, head: str) -> str:
        base = base_ref if base_ref.startswith("refs/") or SHA.match(base_ref) else f"refs/heads/{base_ref}"
        return git("merge-base", base, head, git_dir=self.mirror(project)).strip()

    def is_ancestor(self, project: str, ancestor: str, descendant: str) -> bool:
        proc = subprocess.run(
            ["git", "--git-dir", str(self.mirror(project)), "merge-base", "--is-ancestor", ancestor, descendant],
            capture_output=True,
        )
        return proc.returncode == 0

    def checkout(self, review_key: str, project: str, sha: str) -> Path:
        path = self.review_dir(review_key) / project
        mirror = self.mirror(project)
        if not (path / ".git").exists():
            path.parent.mkdir(parents=True, exist_ok=True)
            git("worktree", "prune", git_dir=mirror)
            git("worktree", "add", "--force", "--detach", str(path), sha, git_dir=mirror)
        else:
            git("checkout", "--quiet", "--force", "--detach", sha, cwd=path)
            # Remove untracked files but keep ignored build outputs for speed.
            git("clean", "-ffdq", cwd=path)
        return path

    def name_status(self, project: str, a: str, b: str) -> list[tuple[str, str]]:
        out = git("-c", "core.quotePath=false", "diff", "--name-status", "--no-renames", a, b, git_dir=self.mirror(project))
        rows = []
        for line in out.splitlines():
            if "\t" in line:
                status, path = line.split("\t", 1)
                rows.append((status, path))
        return rows

    def diff(self, project: str, a: str, b: str, *, path: str | None = None, max_chars: int = 60000) -> str:
        args = ["-c", "core.quotePath=false", "diff", "--no-color", "--unified=5", a, b]
        if path:
            args += ["--", path]
        out = git(*args, git_dir=self.mirror(project))
        if len(out) > max_chars:
            out = out[:max_chars] + f"\n... [diff truncated at {max_chars} of {len(out)} chars; ask for one path]"
        return out

    def show(self, project: str, sha: str, path: str) -> str | None:
        """A file's text at a commit; None when it is not there."""
        proc = subprocess.run(["git", "--git-dir", str(self.mirror(project)), "cat-file", "blob", f"{sha}:{path}"],
                              capture_output=True, timeout=60)
        return proc.stdout.decode(errors="replace") if proc.returncode == 0 else None

    def stat(self, project: str, a: str, b: str) -> str:
        return git("diff", "--shortstat", a, b, git_dir=self.mirror(project)).strip()

    def line_counts(self, project: str, a: str, b: str) -> dict[str, int]:
        out = git("-c", "core.quotePath=false", "diff", "--numstat", "--no-renames", a, b,
                  git_dir=self.mirror(project))
        counts = {}
        for line in out.splitlines():
            added, removed, path = line.split("\t", 2)
            counts[path] = 0 if added == "-" else int(added) + int(removed)
        return counts

    def changeset(self, project: str, *, pr: int, base_ref: str, head_sha: str,
                  previous_head: str | None) -> ChangeSet:
        base = self.merge_base(project, base_ref, head_sha)
        files = self.name_status(project, base, head_sha)
        incremental, rewritten = None, False
        if previous_head and self.has_commit(project, previous_head):
            if self.is_ancestor(project, previous_head, head_sha):
                incremental = self.name_status(project, previous_head, head_sha)
            else:
                rewritten = True
        elif previous_head:
            rewritten = True
        return ChangeSet(
            project=project, pr=pr, base_sha=base, head_sha=head_sha, previous_head=previous_head,
            files=files, incremental_files=incremental, rewritten=rewritten,
            stat=self.stat(project, base, head_sha), lines=self.line_counts(project, base, head_sha),
        )

    def remove_review(self, review_key: str) -> None:
        root = self.review_dir(review_key)
        if not root.exists():
            return
        for project in self.projects:
            wt = root / project
            if (wt / ".git").exists():
                git("worktree", "remove", "--force", str(wt), git_dir=self.mirror(project), check=False)
        shutil.rmtree(root, ignore_errors=True)
