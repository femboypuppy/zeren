# Discord Rich Presence

Optional, off by default. **Settings → Discord** turns it on; Zeren then shows a Discord activity while it runs.
Source: `apps/zgx/src/discord.rs` (host), `apps/zgx/ui/screens/shell/presence.luau` (what is sent),
`apps/zgx/ui/screens/settings/discord.luau` (the page).

## What is shown

| Setting | Shows | Left out when |
| --- | --- | --- |
| Agent | `Using Claude Code`, or `Working with Claude Code` while the open session is working | the switch is off, or the engine has no usage for the scope (then `Using Zeren`) |
| Token usage | `Session: 12.3K tokens (8.1K in · 4.2K out)` | the switch is off. If the agent never reported tokens it reads `Usage unavailable` — never a guess or a zero |
| Estimated cost | `est. $0.42` | the switch is off, or the agent reported no cost |
| Elapsed time | Discord's own "elapsed" timer | the switch is off |
| Usage shown | **Session** (the open chat) or **Total** (everything recorded on this device) | — |

Never sent, whatever the settings: project names, prompts, file paths, conversation contents, branch names.
The host builds the activity from a fixed set of fields (`activity()` in `discord.rs`, and a test pins the keys),
so a new field has to be added there on purpose.

## Where the numbers come from

Everything is read from the engine's usage ledger (`GetUsageReport`, `crates/engine/src/usage.rs`): the tokens
and the cost each harness reported for each turn. **Zeren does not keep a price table and does not compute
prices.** The cost is the harness's own figure, so it already reflects the model, the input/output rates and
cached tokens as that harness counts them. If a harness reports no cost the field is simply absent. A subscription
plan (Claude Code on a subscription, for example) may report no API cost; the page says so and the presence
never implies one. The label is always "est.".

Tokens are `input + output` as reported; cached tokens are not added to them.

## Configuring the Discord application (maintainer step)

Rich Presence needs a Discord application, which only a person with a Discord account can create:

1. Open <https://discord.com/developers/applications>, **New Application**, name it `Zeren` (the name is what
   people see: "Playing Zeren").
2. Copy the **Application ID** (17–20 digits).
3. Under **Rich Presence → Art Assets** upload every PNG in `docs/discord-assets/`, **named exactly as the file**
   (without `.png`): `zeren` is the large picture (`LARGE_IMAGE` in `discord.rs`); `claude`, `openai` (Codex/ChatGPT),
   `antigravity`, `muse`, `cursor`, `opencode`, `devin`, `grok`, `hermes`, `pi` and `omp` (Oh My Pi) are the small corner picture of the agent in use (`agent_icon()` in
   `discord.rs`; shown only when the *Agent* switch is on, and none for an agent without a file). Discord can take a few
   minutes to serve a new asset.
4. Release builds: add a **repository variable** (Settings → Secrets and variables → Actions → Variables) named
   `ZEREN_DISCORD_APP_ID` with the ID; `zgx-build.yml` bakes it in. Otherwise give the ID to the build: set `ZEREN_DISCORD_APP_ID` in the environment of the build (it is read with
   `option_env!`), or put it in `DEFAULT_APP_ID` in `discord.rs`. For testing, setting `ZEREN_DISCORD_APP_ID` when
   launching Zeren overrides both.

This fork's builds ship with its application ID in `DEFAULT_APP_ID` (the ID is public), so nothing needs setting for them. Until an ID is set, the page says "This build has no Discord application ID" and nothing is sent.

## How it behaves

- Talks to the Discord desktop app over its local IPC pipe (`\\?\pipe\discord-ipc-N` on Windows, the
  `discord-ipc-N` socket under `XDG_RUNTIME_DIR`/`TMPDIR` on macOS and Linux, including the Flatpak and Snap
  locations). No network access, no new dependency.
- Discord closed or not installed: the status reads "Waiting for Discord" and Zeren retries every 15 seconds; it
  connects by itself once Discord starts, and reconnects if Discord restarts.
- Updates are sent when something changed, at most every 20 seconds from the app's beat (and shortly after a
  setting changes).
- Turning the switch off clears the activity. When Zeren exits the pipe closes and Discord drops the activity.
- Not supported: Discord's web app and mobile apps (they have no local IPC).

## Tests

`cargo test --features beta --bin zeren-zgx -- discord::` (formatting, privacy, "unavailable" and "no cost"
fallbacks, framing) and `zgx test ui` (`tests/discord_settings.test.luau`).
