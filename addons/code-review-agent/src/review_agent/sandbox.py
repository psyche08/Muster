"""The simulated build environment.

Builds, tests and other commands from the review run in a disposable Docker
container per command, with the project's worktree mounted at /workspace:

* no network by default (`setup` commands, which fetch dependencies, run
  with `setup_network`);
* CPU, memory and process limits, all capabilities dropped,
  no-new-privileges, and the host user's uid so files written into the
  worktree stay removable;
* named cache volumes (for example a cargo registry or npm cache) so
  repeated rounds do not refetch everything.

Several projects can be brought up together with Docker Compose for
integration tests; each project's worktree path is passed to the compose
file as REVIEW_WS_<PROJECT>.

The "local" backend runs commands directly on the host, for a machine
without Docker. It is for trusted repositories only: PR code (build scripts,
tests, install hooks) then runs as you, with your files and network. It does
keep credentials out of reach of the environment: commands get only the
variables in LOCAL_ENV_PASSTHROUGH and sandbox.env_passthrough, plus the
project's env, never the agent's API key or OAuth token.
"""

from __future__ import annotations

import hashlib
import os
import shlex
import signal
import subprocess
import time
import uuid
from dataclasses import asdict, dataclass
from pathlib import Path

from .config import LOCAL_ENV_PASSTHROUGH, IntegrationConfig, ProjectConfig, SandboxConfig


class SandboxError(RuntimeError):
    pass


@dataclass(frozen=True)
class RunResult:
    label: str
    command: str
    exit_code: int
    duration_s: float
    timed_out: bool
    output_tail: str
    log_path: str
    backend: str

    @property
    def passed(self) -> bool:
        return self.exit_code == 0 and not self.timed_out

    def as_dict(self) -> dict[str, object]:
        return asdict(self)

    def render(self) -> str:
        state = "TIMED OUT" if self.timed_out else ("PASSED" if self.passed else f"FAILED (exit {self.exit_code})")
        return (
            f"[{self.label}] {state} in {self.duration_s:.1f}s via {self.backend}\n"
            f"command: {self.command}\nfull log: {self.log_path}\n--- output tail ---\n{self.output_tail}"
        )


class Sandbox:
    def __init__(self, cfg: SandboxConfig, projects: dict[str, ProjectConfig]) -> None:
        self.cfg = cfg
        self.projects = projects
        self._images: dict[str, str] = {}

    # ---- images -----------------------------------------------------------------

    def image_for(self, project: str, log_dir: Path) -> str:
        if project in self._images:
            return self._images[project]
        p = self.projects[project]
        if p.dockerfile:
            dockerfile = Path(p.dockerfile)
            digest = hashlib.sha256(dockerfile.read_bytes()).hexdigest()[:12]
            tag = f"review-agent/{project}:{digest}"
            inspect = subprocess.run([self.cfg.docker_bin, "image", "inspect", tag], capture_output=True)
            if inspect.returncode != 0:
                log = log_dir / f"{project}-image-build.log"
                log.parent.mkdir(parents=True, exist_ok=True)
                with log.open("w") as fh:
                    proc = subprocess.run(
                        [self.cfg.docker_bin, "build", "-t", tag, "-f", str(dockerfile), str(dockerfile.parent)],
                        stdout=fh, stderr=subprocess.STDOUT, timeout=self.cfg.timeout_s,
                    )
                if proc.returncode != 0:
                    raise SandboxError(f"building the {project} image failed; see {log}")
            image = tag
        elif p.image:
            image = p.image
        else:
            raise SandboxError(f"project {project} has no image or dockerfile")
        self._images[project] = image
        return image

    # ---- commands ---------------------------------------------------------------

    def docker_run_argv(self, project: str, worktree: Path, command: str, *, image: str, network: str,
                        name: str) -> list[str]:
        p = self.projects[project]
        argv = [
            self.cfg.docker_bin, "run", "--rm", "--init", "--name", name,
            "--network", network,
            "--cpus", self.cfg.cpus,
            "--memory", self.cfg.memory,
            "--pids-limit", str(self.cfg.pids_limit),
            "--cap-drop", "ALL",
            "--security-opt", "no-new-privileges",
            "-v", f"{worktree}:/workspace",
            "-w", "/workspace",
            "-e", "CI=1",
            "-e", "HOME=/tmp/home",
        ]
        if self.cfg.run_as_host_user and hasattr(os, "getuid"):
            argv += ["--user", f"{os.getuid()}:{os.getgid()}"]
        for mount, volume in sorted(p.cache_volumes.items()):
            argv += ["-v", f"{volume}:{mount}"]
        for key, value in sorted(p.env.items()):
            argv += ["-e", f"{key}={value}"]
        argv += [image, "sh", "-lc", f"mkdir -p /tmp/home && {command}"]
        return argv

    def run(self, project: str, worktree: Path, command: str, *, log_path: Path, label: str,
            network: str | None = None, timeout_s: int | None = None) -> RunResult:
        timeout = int(timeout_s or self.cfg.timeout_s)
        log_path.parent.mkdir(parents=True, exist_ok=True)
        if self.cfg.backend == "docker":
            name = f"review-{project}-{uuid.uuid4().hex[:10]}"
            image = self.image_for(project, log_path.parent)
            argv = self.docker_run_argv(project, worktree, command, image=image,
                                        network=network or self.cfg.network, name=name)
            return self._exec(argv, cwd=None, log_path=log_path, label=label, command=command, timeout=timeout,
                              on_timeout=lambda: subprocess.run([self.cfg.docker_bin, "kill", name],
                                                                capture_output=True))
        env = {**self.local_env(), **self.projects[project].env, "CI": "1"}
        return self._exec(["sh", "-lc", command], cwd=worktree, log_path=log_path, label=label,
                          command=command, timeout=timeout, env=env)

    def local_env(self, environ: dict[str, str] | None = None) -> dict[str, str]:
        """The part of this process's environment that local commands may see."""
        source = os.environ if environ is None else environ
        names = (*LOCAL_ENV_PASSTHROUGH, *self.cfg.env_passthrough)
        return {name: source[name] for name in names if name in source}

    def run_step(self, project: str, worktree: Path, step: str, *, log_dir: Path) -> RunResult:
        steps = self.projects[project].steps
        if step not in steps:
            raise SandboxError(f"project {project} has no step {step!r}; steps: {sorted(steps)}")
        return self.run(project, worktree, steps[step], log_path=log_dir / f"{project}-{step}.log",
                        label=f"{project}:{step}")

    def setup(self, project: str, worktree: Path, *, log_dir: Path) -> list[RunResult]:
        results = []
        for i, command in enumerate(self.projects[project].setup):
            result = self.run(project, worktree, command, log_path=log_dir / f"{project}-setup-{i}.log",
                              label=f"{project}:setup[{i}]", network=self.cfg.setup_network)
            results.append(result)
            if not result.passed:
                break
        return results

    def integration(self, profile: IntegrationConfig, worktrees: dict[str, Path], *, project_name: str,
                    log_dir: Path) -> RunResult:
        if self.cfg.backend != "docker":
            raise SandboxError("integration profiles need the docker sandbox backend")
        missing = [p for p in profile.projects if p not in worktrees]
        if missing:
            raise SandboxError(f"integration {profile.name} needs worktrees for {missing}")
        env = {**os.environ}
        for proj in profile.projects:
            env[f"REVIEW_WS_{proj.upper().replace('-', '_')}"] = str(worktrees[proj])
        compose = [self.cfg.docker_bin, "compose", "-p", project_name, "-f", profile.compose_file]
        log_path = log_dir / f"integration-{profile.name}.log"
        try:
            return self._exec(
                compose + ["up", "--build", "--abort-on-container-exit", "--exit-code-from", profile.test_service],
                cwd=Path(profile.compose_file).parent, log_path=log_path, label=f"integration:{profile.name}",
                command=f"compose up ({profile.test_service})", timeout=profile.timeout_s, env=env,
            )
        finally:
            subprocess.run(compose + ["down", "-v", "--remove-orphans"], env=env, capture_output=True,
                           cwd=Path(profile.compose_file).parent, timeout=600)

    def _exec(self, argv: list[str], *, cwd: Path | None, log_path: Path, label: str, command: str,
              timeout: int, env: dict[str, str] | None = None, on_timeout=None) -> RunResult:
        start = time.monotonic()
        timed_out = False
        with log_path.open("wb") as fh:
            fh.write(f"$ {shlex.join(argv)}\n".encode())
            fh.flush()
            proc = subprocess.Popen(argv, cwd=cwd, stdout=fh, stderr=subprocess.STDOUT, env=env,
                                    start_new_session=True)
            try:
                code = proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                timed_out = True
                if on_timeout:
                    on_timeout()
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                code = proc.wait()
        return RunResult(
            label=label, command=command, exit_code=code, duration_s=time.monotonic() - start,
            timed_out=timed_out, output_tail=_tail(log_path, self.cfg.output_tail_chars),
            log_path=str(log_path), backend=self.cfg.backend,
        )


def _tail(path: Path, chars: int) -> str:
    data = path.read_bytes()
    text = data[-chars * 2:].decode("utf-8", errors="replace")
    if len(text) > chars:
        text = "...\n" + text[-chars:]
    return text
