"""The review kit (skills and vendored guidance), how both engines load it,
and the redaction applied to published reports."""

from __future__ import annotations

import json
import re

from conftest import make_config
from review_agent.kit import KIT_DIR, PLUGIN_NAME, REVIEW_SKILLS, claude_skill, skill_file
from review_agent.report import redact
from review_agent.runner import DENIED_TOOLS, ClaudeAgentRunner, path_guard, subagents


def frontmatter(text: str) -> dict[str, str]:
    match = re.match(r"^---\n(.*?)\n---\n", text, re.S)
    assert match, "SKILL.md starts with YAML frontmatter"
    return dict(line.split(": ", 1) for line in match.group(1).splitlines() if ": " in line)


def test_kit_is_a_plugin_whose_skills_are_all_listed():
    plugin = json.loads((KIT_DIR / ".claude-plugin" / "plugin.json").read_text())
    assert plugin["name"] == PLUGIN_NAME
    assert sorted(p.name for p in (KIT_DIR / "skills").iterdir()) == sorted(REVIEW_SKILLS)
    for name in REVIEW_SKILLS:
        text = skill_file(name).read_text()
        meta = frontmatter(text)
        assert meta["name"] == name and 20 < len(meta["description"]) <= 1024
        for ref in re.findall(r"references/[\w./-]+\.md", text):
            assert (skill_file(name).parent / ref).is_file(), f"{name} points at missing {ref}"


def test_vendored_guidance_is_listed_and_licensed():
    upstream = (KIT_DIR / "UPSTREAM.md").read_text()
    vendored = [p for p in KIT_DIR.glob("skills/*/references/**/*.md")]
    assert vendored
    for path in vendored:
        rel = path.relative_to(KIT_DIR / "skills").as_posix()
        top = rel.split("/references/")[1].split("/")[0]
        assert top in upstream, f"{rel} is not listed in UPSTREAM.md"
    for name in ("anthropics-claude-plugins-official.LICENSE", "openai-codex.LICENSE", "openai-codex.NOTICE",
                 "openai-skills-security-best-practices.LICENSE.txt"):
        assert (KIT_DIR / "licenses" / name).is_file()


def test_claude_loads_the_kit_as_a_plugin(tmp_path, repos):
    from review_agent.runner import AgentRequest

    cfg = make_config(tmp_path, repos)
    opts = ClaudeAgentRunner(cfg, {}).build_options(
        AgentRequest(prompt="p", system_prompt="s", cwd=tmp_path, tools=_tools(cfg, tmp_path), max_budget_usd=1.0))
    assert opts.plugins == [{"type": "local", "path": str(KIT_DIR)}]
    assert opts.skills == [claude_skill(s) for s in REVIEW_SKILLS]
    assert opts.setting_sources == []  # the PR's own .claude/ skills stay unloaded
    assert "Skill" not in DENIED_TOOLS
    agents = subagents(cfg, _tools(cfg, tmp_path))
    assert claude_skill("simplicity-review") in agents["project-reviewer"].skills
    assert agents["cross-project-analyst"].skills == [claude_skill("cross-project-review")]


def test_path_guard_lets_skills_read_their_references(tmp_path):
    from test_sandbox_runner import _decide

    root = tmp_path / "ws"
    root.mkdir()
    hook = path_guard(root)
    reference = skill_file("correctness-review").parent / "references" / "codex-review-rubric.md"
    assert _decide(hook, "Read", {"file_path": str(reference)}, root) == "pass"
    assert _decide(hook, "Read", {"file_path": str(KIT_DIR.parent / "config.py")}, root) == "deny"


def test_redact_removes_secrets_from_reports():
    env = {"MY_API_KEY": "synthetic-key-0123456789", "SHORT_TOKEN": "abc", "HOME": "/srv/dev-a",
           "EDITOR": "/usr/bin/synthetic-editor"}
    pem = "-----{} OPENSSH PRIVATE KEY-----"  # assembled, so the fixture is not itself a key block
    text = (f"key synthetic-key-0123456789 in /srv/dev-a/ws/app.py, not /srv/dev-ab, via /usr/bin/synthetic-editor"
            f"\n{pem.format('BEGIN')}\nAAAA\n{pem.format('END')}\nabc")
    out = redact(text, env)
    assert "synthetic-key" not in out and "[redacted MY_API_KEY]" in out
    assert "AAAA" not in out and "[redacted private key]" in out
    assert "in ~/ws/app.py" in out and "not /srv/dev-ab" in out  # the home directory only
    assert out.endswith("abc") and "/usr/bin/synthetic-editor" in out  # short values and non-secrets stay


def _tools(cfg, tmp_path):
    from review_agent.memory import MemoryStore
    from review_agent.sandbox import Sandbox
    from review_agent.store import Store
    from review_agent.tools import ReviewTools
    from review_agent.workspace import Workspaces

    return ReviewTools(memory=MemoryStore(Store(tmp_path / "db.sqlite")), memory_policy="pending",
                       sandbox=Sandbox(cfg.sandbox, cfg.projects), workspaces=Workspaces(cfg.state_dir, cfg.projects),
                       scopes={}, integrations={}, log_dir=tmp_path, requirement=None, compose_project="p",
                       allow_exec=False)


def test_a_fix_turn_writes_only_inside_its_checkout(tmp_path):
    from test_sandbox_runner import _decide

    root = tmp_path / "fix"
    (root / "proj" / ".git").mkdir(parents=True)
    review = path_guard(root)
    fix = path_guard(root, writable=True)
    inside = str(root / "proj" / "app.py")
    assert _decide(review, "Edit", {"file_path": inside}, root) == "deny"
    assert _decide(fix, "Edit", {"file_path": inside}, root) == "pass"
    assert _decide(fix, "Write", {"file_path": "proj/new.py"}, root) == "pass"
    assert _decide(fix, "Write", {"file_path": str(tmp_path / "elsewhere.py")}, root) == "deny"
    assert _decide(fix, "Edit", {"file_path": "../fix/../x.py"}, root) == "deny"
    assert _decide(fix, "Write", {"file_path": str(root / "proj" / ".git" / "config")}, root) == "deny"
    assert _decide(fix, "Bash", {"command": "ls"}, root) == "deny"


def test_a_resumed_session_is_charged_for_its_new_turn_only(tmp_path):
    import pytest

    from review_agent.runner import SessionCosts

    costs = SessionCosts(tmp_path)
    assert costs.charge(None, "s1", 1.5) == 1.5
    assert costs.charge("s1", "s1", 1.62) == pytest.approx(0.12)
    assert costs.charge("s1", "s1", 2.0) == pytest.approx(0.38)
    assert costs.charge("unknown", "s2", 0.4) == 0.4
    # A total below what was known: the session was not restored; all of it is new.
    assert costs.charge("s1", "s1", 0.3) == 0.3
