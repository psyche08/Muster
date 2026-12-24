---
paths: *.sh, *.bash, *.zsh, *.command
---
- Failures that go unnoticed: no `set -e`, a failing command on the left of a
  pipe without `pipefail`, `local x=$(cmd)`, `|| true` on a step that matters.
- Unquoted variables with spaces, globs or empty values; above all in `rm`,
  `mv` and `rsync --delete`, where an empty variable widens the target.
- Input from outside put into `eval`, `sh -c`, `ssh` or a remote command.
- Predictable temporary files, no cleanup on exit, and secrets in arguments,
  logs or `set -x` output.
- Options that differ between GNU and BSD tools, or features the script's
  shebang shell does not have.
- Steps that are not safe to run again after a failure halfway.
