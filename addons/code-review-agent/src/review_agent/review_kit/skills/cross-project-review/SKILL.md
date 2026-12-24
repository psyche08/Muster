---
name: cross-project-review
description: Check the contracts between projects when a change in one repository affects another - APIs, schemas, shared types, events, migrations, configuration - using the other projects' code and the team's knowledge. Use whenever the workspace holds more than one project or the change touches an interface other projects consume.
---

# Cross-project review

The workspace holds the project under review and, as context, other
projects: open PRs linked to the same requirement (at their head revision)
and related projects (at their default branch). Read them; they are how you
find the consumers and producers of what this change touches.

1. List every interface the change touches that crosses a project boundary:
   HTTP/gRPC/GraphQL endpoints, protobuf/OpenAPI/JSON schemas, shared types
   and packages, message and event formats, database schemas and
   migrations, configuration keys and feature flags, file formats, CLI
   arguments.
2. For each, find the other side with Grep in the other projects and
   compare at the revisions in the workspace: field names, types,
   optionality and defaults, enum values, error codes, pagination, auth,
   versioning.
3. Check deploy order: can either side ship first without breaking the
   other? Is a migration backward compatible with the running version?
4. Check completeness: a project that must change for this requirement but
   has no PR, or a linked PR that does not yet implement its side.
5. Use the team knowledge in the prompt (recorded contracts, decisions and
   earlier PRs) and say when the change contradicts it.

Report each contract with both sides' `file:line`, the risk (none, low,
medium, high) and what must change on which side. Raise a finding on the
project under review when its side is the one to fix; when the other side
must change, say so in the contract entry, since that project is reviewed in
its own session.
