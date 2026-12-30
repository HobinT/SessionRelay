# SessionRelay DSH bridge

This Host-only bundle lets SessionRelay import a DSH project pack into DSH.
SessionRelay writes a job under `DSH_HOME/sessionrelay-bridge/inbox`; the bridge
validates and restores the sessions through DSH's native session persistence,
workspace registry, projection cache, and attachment service. It never edits or
assembles zstd/JSONL session logs itself.

## Requirements

- DSH 0.2.2-rc.5 or a compatible build with the Session, JSONL persistence,
  workspace, projection-cache, and local-attachment services composed.
- SessionRelay produces an extracted project pack plus a job file. The pack
  must use `sessionrelay.archive/1` with `project.agent = "deepseek-harness"`.

## Job directory

- Inbox: `DSH_HOME/sessionrelay-bridge/inbox`
- Results: `DSH_HOME/sessionrelay-bridge/outbox`
- Heartbeat: `DSH_HOME/sessionrelay-bridge/heartbeat.json`

A job file is `<id>.job.json`. It contains `version`, `id`, `mode`
(`plan` or `apply`), `packDir`, `targetProject`, and optional `workspaceTitle`.
Apply jobs must also set `apply: true`. The bridge writes
`<id>.result.json` and removes the job after the result is durable.

## Limits

- Only the current DSH v4 session format is imported.
- Seeded/forked sessions and arbitrary file attachments are refused rather than
  partially rewritten.
- New sessions are additive: existing session ids are reported as conflicts and
  never overwritten. The DSH API has no transaction that can roll back a
  partially written import.
- The bridge restores images through the target attachment service and requires
  the returned attachment id to remain unchanged.
- The bridge must be mounted in the DSH profile that owns the target sessions;
  installing it in a different profile does not move sessions between profiles.
