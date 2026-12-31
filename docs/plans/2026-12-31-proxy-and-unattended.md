# Company certificates and runs with nobody there: v1.3.24

Two gaps that keep people from using dcode-ai at work or in scripts.

## 1. `[network] ca_bundle`
Company proxies re-sign HTTPS with their own certificate.
- `[network] ca_bundle = "~/corp.pem"` (PEM, one or many) is trusted **as well
  as** the system's certificates, never instead of them.
- Order: `DCODE_AI_CA_BUNDLE`, the config, `NODE_EXTRA_CA_CERTS` (people set it
  for Claude Code already).
- All HTTP clients are made in `core/src/http.rs`, so it is one place. Slack's
  socket gets the same certificates. The user's `claude` program gets the file
  as `NODE_EXTRA_CA_CERTS`.
- Whoever holds that certificate's key can read the traffic. So only the
  user's own config and environment count: a project's `.dcode.toml`,
  `.dcode-ai/config.local.toml` and `.env` can't set it, trusted or not.
- A file that was named but can't be read stops the start with a clear
  message. A bad `NODE_EXTRA_CA_CERTS` only warns (as Node does).
- A certificate error from a provider names the setting. `doctor` shows it.
- Not covered: peer-to-peer invites, git and commands the agent runs.

## 2. `--unattended`
Today a `-p` run ends at the first action that needs approval, and a question
waits five minutes for nobody.
- With the flag (`-p`, `run`, `spawn`, `--pipe`): an action that needs approval
  is refused, the agent is told that nobody is there, and it carries on with
  the rest. It never allows more than before.
- A question takes the suggested answer at once. That answer never counts as
  the user's word for auto mode's check.
- Reaching the cost budget still ends the run.
- Sub-agents behave the same.
- At the end the refused actions are listed: on stderr, and as `refused` in
  `--json`. The exit code stays 0; without the flag nothing changes (exit 13).
- Scheduled runs use it by themselves.
- Not for the interactive screen: there it is an error.
