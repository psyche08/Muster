"""The review kit: Agent Skills that both reviewers load.

The kit is a Claude Code plugin directory (`review_kit/`) whose skills use
the open SKILL.md format, so the same files serve both engines: Claude loads
them through the SDK's `plugins` option, Codex receives them as skill inputs.
`review_kit/UPSTREAM.md` lists the official guidance vendored into it.
"""

from __future__ import annotations

from pathlib import Path

KIT_DIR = Path(__file__).resolve().parent / "review_kit"
PLUGIN_NAME = "review-kit"

# Every review applies these lenses; each maps to one of the review
# requirements (correctness, design choice, simplicity and duplication,
# developer-facing comments, security, cross-project contracts).
REVIEW_SKILLS = (
    "correctness-review",
    "design-review",
    "simplicity-review",
    "comment-review",
    "security-review",
    "cross-project-review",
)


def skill_file(name: str) -> Path:
    return KIT_DIR / "skills" / name / "SKILL.md"


def claude_skill(name: str) -> str:
    """The plugin-qualified name the Claude SDK uses for a kit skill."""
    return f"{PLUGIN_NAME}:{name}"
