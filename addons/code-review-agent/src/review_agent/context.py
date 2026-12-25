"""Plain data handed from the orchestrator to the prompt builder and tools."""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path

from .memory import Memory
from .workspace import ChangeSet

# How a project takes part in a round. Each PR is reviewed in its own
# session ("primary"); the other open PRs of its requirement ("linked") and
# the projects configured as related ("related", at their default branch)
# are checked out beside it so the reviewer can read both sides of a
# contract.
ROLES = ("primary", "linked", "related")


@dataclass(frozen=True)
class ProjectScope:
    project: str
    role: str
    worktree: Path
    steps: tuple[str, ...]
    has_setup: bool
    review_notes: str
    # PR fields; a related project has no PR, so pr is 0 and changes None.
    pr: int = 0
    title: str = ""
    body: str = ""
    author: str = ""
    base_ref: str = ""
    changes: ChangeSet | None = None
    head_sha: str = ""


@dataclass(frozen=True)
class FindingView:
    id: str
    project: str
    file: str
    line: int | None
    severity: str
    category: str
    title: str
    detail: str
    status: str
    resolution_note: str
    first_round: int


@dataclass(frozen=True)
class RefutedFinding:
    """A finding of an earlier round that the reviewers refuted; never published."""

    project: str
    file: str
    line: int | None
    title: str
    evidence: str
    round: int
    head_sha: str


@dataclass(frozen=True)
class CommentView:
    project: str
    pr: int
    author: str
    body: str


@dataclass(frozen=True)
class PrContext:
    """What the knowledge base keeps about one PR after its rounds."""

    project: str
    pr: int
    requirement: str | None
    title: str
    summary: str
    design: dict
    files: list[str]
    verdict: str
    round: int
    state: str

    def render(self, max_chars: int = 600) -> str:
        head = f"{self.project}#{self.pr} \"{self.title}\" ({self.state}, round {self.round}, {self.verdict})"
        design = self.design or {}
        lines = [head]
        if design.get("applies"):
            lines.append(f"  design ({design.get('verdict')}): {design.get('approach', '')}")
            if design.get("rationale"):
                lines.append(f"  why: {design['rationale']}")
        summary = " ".join(self.summary.split())
        if summary:
            lines.append(f"  summary: {summary}")
        text = "\n".join(lines)
        return text if len(text) <= max_chars else text[: max_chars - 3] + "..."


@dataclass(frozen=True)
class RoundContext:
    review_key: str
    round_no: int
    trigger: str
    trigger_comment: CommentView | None
    requirement_id: str | None
    requirement_title: str
    requirement_description: str
    scopes: dict[str, ProjectScope]
    open_findings: list[FindingView]
    dismissed_findings: list[FindingView]
    refuted_findings: list[RefutedFinding]
    comments: list[CommentView]
    memories: list[Memory]
    integrations: list[str]
    budget_usd: float
    # Integration profiles that can be started for reviewers' own commands.
    environments: list[str] = field(default_factory=list)
    language: str = "English"
    previous_summary: str | None = None
    notes: list[str] = field(default_factory=list)
    # Messages from the operator in the app, since the last round. Unlike PR
    # comments these are trusted instructions.
    operator_messages: list[str] = field(default_factory=list)
    # Knowledge: earlier PRs that touched the same files, and the latest
    # state of the other PRs of this requirement.
    earlier_prs: list[PrContext] = field(default_factory=list)
    sibling_prs: list[PrContext] = field(default_factory=list)
    # Rules for the types of the changed files (rules.render), and the file
    # in the workspace that holds them for subagents.
    rules: str = ""
    rules_file: str = ""
    # A large change, split into groups of files (groups.plan).
    groups: list[list[str]] = field(default_factory=list)

    @property
    def primary(self) -> ProjectScope:
        return next(s for s in self.scopes.values() if s.role == "primary")
