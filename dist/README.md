# Packaging

Releases ship the **zgx** desktop app (`apps/zgx`, built with `--features beta`)
alongside `zeren-engine` built from the same commit (`.github/workflows/release.yml`
→ `.github/workflows/zgx-build.yml`). Each platform packages `ui/` and
`plugins-builtin/` beside the binary so templates inherit from Zeren's scripts.
The engine must be built with `LUAU_CXXFLAGS=-DNDEBUG` (release scripts refuse
an engine compiled with Luau asserts).

## Linux

```sh
LUAU_CXXFLAGS=-DNDEBUG cargo build --release --locked -p zeren --bin zeren-engine
ZGX_VERSION="$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')" \
ZGX_ENGINE="$PWD/target/release/zeren-engine" \
  scripts/package-linux.sh
```

Produces `target/package/zeren-<version>-linux-<arch>.tar.gz` containing:

- `zeren` — the ZGX desktop app and CLI dispatcher (`zeren headless` and other
  engine subcommands hand off to `zeren-engine` beside it)
- `zeren-engine` — the background engine binary
- `ui/` and `plugins-builtin/` — Zeren's Luau interface and built-in plugins
- `zeren.desktop` — XDG desktop entry template (`Exec=zeren` for packagers;
  the installers rewrite `Exec`, `TryExec`, and `Icon` to absolute paths under
  `~/.zeren/app/current`, since `~/.local/bin` is often not on a desktop
  session's `PATH`)
- `zeren.png` — 1024×1024 Zeren app icon (`scripts/make-app-icons.py`)
- `install.sh` — installs into `~/.zeren/app/<version>` behind a `current`
  symlink (the curl installer's layout, which the in-app updater manages),
  links `~/.local/bin/zeren` to it, and writes the desktop entry and icon under
  `$XDG_DATA_HOME` (default `~/.local/share`). The curl installer does the same
  from the extracted tarball; `scripts/test-linux-desktop-entry.sh` checks both

Without `ZGX_VERSION` / `ZGX_ENGINE`, `scripts/package-linux.sh` packages the
standalone `apps/zeren` CLI/engine binaries (`PROFILE=debug` for a fast CI
smoke package).

## macOS

Requires a macOS host (Apple silicon, macOS 13+ minimum) and **Zig 0.16**
(`brew install zig@0.16`, for Ghostty terminals in `apps/zgx`):

```sh
LUAU_CXXFLAGS=-DNDEBUG cargo build --release --locked -p zeren --bin zeren-engine
ZGX_VERSION="$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')" \
ZGX_ENGINE="$PWD/target/release/zeren-engine" \
  scripts/package-zgx-macos.sh
```

Produces, under `target/package-zgx/`:

- `Zeren.app` — with `Contents/MacOS/zeren` (the ZGX app),
  `Contents/MacOS/Zeren Engine` (the engine helper), and
  `Contents/Resources/{ui,plugins-builtin,zeren.icns,Assets.car,licenses}`
- `zeren-<version>-macos-<arch>.dmg` — distributable disk image
- `zeren-<version>-macos-<arch>-app.tar.gz` — auto-updater archive

The script runs `scripts/macos-app-icon.sh` (`Assets.car` from
`dist/macos/Zeren.icon` on Xcode 26+, plus `zeren.icns` from
`dist/macos/icon-1024.png`), ad-hoc signs by default, and signs/notarizes when
`CODESIGN_IDENTITY` and `NOTARY_KEY_PATH` / `NOTARY_KEY_ID` / `NOTARY_ISSUER_ID`
are set.

## Windows

Requires Inno Setup 6 (`winget install JRSoftware.InnoSetup`):

```powershell
$env:LUAU_CXXFLAGS = '-DNDEBUG'
cargo build --release --locked -p zeren --bin zeren
$version = (Select-String -Path Cargo.toml -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches.Groups[1].Value
./scripts/package-windows.ps1 `
  -ReleasesUrl https://zeron.sh/releases `
  -ZgxVersion $version `
  -ZgxEngine "$PWD\target\release\zeren.exe"
```

Produces, under `target/package/`:

- `zeren-<version>-windows-<arch>-setup.exe` — the per-user installer built
  from `dist/windows/zeren.iss` with Inno Setup 6
- `zeren-<version>-windows-<arch>.zip` — the portable package containing
  `zeren.exe`, `zeren-update.json`, and `beta\<version>\{ui,plugins-builtin,engine\zeren.exe}`
- `zeren-<version>-windows-<arch>.exe` — the standalone executable for legacy
  in-place updaters (on first run it fetches the matching zip to populate its
  version folder; omitted on beta builds)

Omitting `-ZgxVersion` / `-ZgxEngine` packages the standalone `apps/zeren`
CLI/engine binary (exercised by Windows CI installer/CLI smoke tests via
`scripts/test-windows-installer.ps1`).
