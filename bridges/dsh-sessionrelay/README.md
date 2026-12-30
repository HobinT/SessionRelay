# SessionRelay DSH bridge

Host-only DSH bundle for importing SessionRelay DSH project packs through the
DSH session-persistence, workspace, projection-cache, and attachment APIs.

Install the directory in DSH with Plugins > Add plugin (or `dsh plugin --profile
<name> add <directory>`), then boot that profile with the bundle enabled. The
bridge watches `DSH_HOME/sessionrelay-bridge/inbox`; SessionRelay will create
jobs and collect results once the bridge is available.

See [docs/DETAIL.md](docs/DETAIL.md) for the protocol and limits.
