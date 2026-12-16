"""Plain data handed from the orchestrator to the prompt builder and tools."""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path

from .memory import Memory
from .workspace import ChangeSet


@dataclass(frozen=True)
class ProjectScope:
    project: str
    pr: int
    title: str
    body: str
    author: str
    base_ref: str
    worktree: Path
    changes: ChangeSet
    steps: tuple[str, ...]
    has_setup: bool
    review_notes: str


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
class CommentView:
    project: str
    pr: int
    author: str
    body: str


@dataclass(frozen=True)
class RoundContext:
    review_key: str
    kind: str                      # "pr" | "requirement"
    round_no: int
    trigger: str
    trigger_comment: CommentView | None
    requirement_id: str | None
    requirement_title: str
    requirement_description: str
    scopes: dict[str, ProjectScope]
    open_findings: list[FindingView]
    dismissed_findings: list[FindingView]
    comments: list[CommentView]
    memories: list[Memory]
    integrations: list[str]
    budget_usd: float
    previous_summary: str | None = None
    notes: list[str] = field(default_factory=list)
