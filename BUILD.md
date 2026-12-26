# Building and releasing Perfect Sync

Development mode uses Vite hot reload. A packaged build embeds the frontend in a
native Tauri application; end users do not need Node.js or Rust.

## Build prerequisites

- **All hosts:** Rust 1.94.0 (the workspace MSRV and release toolchain), Node.js
  20.19+ or 22.12+, and pnpm 9.15.9.
- **Windows:** Microsoft C++ Build Tools and WebView2 (included with current
  Windows).
- **Linux:** `libwebkit2gtk-4.1-dev`, `libappindicator3-dev`, `libdbus-1-dev`,
  `librsvg2-dev` and `patchelf`; RPM packaging also needs `rpm`. The exact Ubuntu
  packages are in `.github/workflows/release.yml`.
- **macOS:** Xcode command-line tools.

Cargo fetches the single-instance and deep-link plugins from the same pinned
[Tauri revision](https://github.com/tauri-apps/plugins-workspace/pull/3759).
The published single-instance 2.5.5 still uses zbus 5. Keep both plugins on one
source so that forwarded links reach the same deep-link plugin as startup links.

Install the locked frontend dependencies:

```sh
pnpm install --frozen-lockfile
```

## Development

```sh
pnpm tauri dev    # native window with Vite hot reload
pnpm dev          # browser-only mock-data UI at http://localhost:1420
```

For the renderer regression checks, run `pnpm dev` and open
`http://localhost:1420/tests/renderer.html` in a browser. The page mounts the app
against a disposable IPC fixture. It reports pass or failure in the page title and
browser console. It does not launch games or access native settings.

Run `node scripts/refresh-discovery.mjs` to update the optional release statistics
in `catalog/discovery.json` before a release. This uses one public GitHub API
request per catalog repository. Browsing and building use the checked-in snapshot;
installation resolves files independently.

## Local packaged builds

The Windows-only quick path builds the frontend and Rust application, creates an
NSIS installer, and leaves the directly runnable executable beside it:

```powershell
pnpm run build:exe
# equivalent repository helper:
./scripts/build.ps1
```

| Local Windows output | Purpose |
| --- | --- |
| `target/release/app.exe` | Uninstalled local smoke-test executable; release automation does not upload this loose file |
| `target/release/bundle/nsis/Perfect Sync_<version>_x64-setup.exe` | NSIS installer |

For a package native to the current host, use Tauri's build command. The release
workflow makes target selection explicit:

```sh
# Linux x64
pnpm tauri build --target x86_64-unknown-linux-gnu

# macOS Intel
pnpm tauri build --target x86_64-apple-darwin

# macOS Apple Silicon
pnpm tauri build --target aarch64-apple-darwin
```

Targeted outputs live under `target/<target>/release/bundle/`. Production binaries
use Tauri's `custom-protocol` feature and embedded `dist` assets; they do not require
`localhost:1420`. Use a Tauri build so `beforeBuildCommand` regenerates the frontend.
Plain `cargo build --release` can embed an existing, stale `dist` directory and is not
the packaging command.

## Release packages and support

| Release job | Uploaded packages | Game launch expectation |
| --- | --- | --- |
| Windows x64 | MSI and NSIS installers | Primary target; launches the Windows game natively |
| Linux x64 | DEB, RPM, and AppImage | Experimental; native Perfect Sync app launches the Windows game through Proton, Wine, or Bottles |
| macOS x64 | DMG | Experimental; native Perfect Sync app launches the Windows game through CrossOver, Whisky, or Wine |
| macOS arm64 | DMG | Experimental; launches the Windows game through MetalSharp, CrossOver, Whisky, or Wine |

These packages compiling, passing tests, and having valid container/file structure in
CI is **build validation**, not proof of correct behavior on real hardware or with a
particular game version, store client, prefix, bottle, or compatibility runtime.
Linux/macOS game integration still requires representative real-host end-to-end
validation. A protected native Microsoft Store / Game Pass copy under `WindowsApps`
must be copied to a normal writable folder before Perfect Sync can manage that copy.

### Linux game sources

Use native Steam for Proton. Start the original game once with the Proton version
you selected for Among Us, then close it. Perfect Sync reads Steam's library
registrations, per-game compatibility setting, and initialized prefix. The game,
prefix, Proton tool, and required Steam Linux Runtime can be in separate libraries.
For a custom Proton build, register it in Steam's `compatibilitytools.d` folder.
`STEAM_COMPAT_CLIENT_INSTALL_PATH` can identify an additional native client.
`STEAM_COMPAT_TOOL_PATHS` can identify an installed tool with a valid manifest.
Neither overrides a conflicting registration or per-game selection.

Play starts the isolated profile executable directly. Keep the client, tool,
runtime, and prefix available even when the original game's drive is offline.
If multiple clients claim the same folder, remove the duplicate registration
and select the source again. Flatpak Steam is unsupported because Perfect Sync
cannot verify access to the isolated copy inside that sandbox.

For Wine, select the original game inside its prefix's `drive_c`. For a game
outside a prefix, start Perfect Sync with `WINEPREFIX` set to the initialized
prefix before saving the source. Otherwise it uses `~/.wine`. The saved source
keeps that choice across restarts and **Check original**. To switch prefixes,
set `WINEPREFIX`, select the game folder again and save.

For Bottles, select the game inside a registered bottle. Allow the bottle to
inherit `WINEDLLOVERRIDES` or set `winhttp` to native, builtin in Bottles.
Flatpak Bottles must have access to the profile workspace. Perfect Sync passes
the loader override to the game process without editing the prefix registry.

### MetalSharp on Apple silicon

Install the Windows version of Among Us through Steam or Epic and launch it once
before setup. Close the game, then choose its original folder in Perfect Sync.

- **MetalSharp app:** Perfect Sync uses the app’s active Wine runtime and store
  prefix under `~/.metalsharp` or `METALSHARP_HOME`, including registered external
  libraries. Switch engines in MetalSharp.
- **[Standalone MetalSharp Wine](https://github.com/metalsharp/MetalSharp-Wine):**
  Put `MetalSharp-Wine.app` (FEX, no Rosetta required) or
  `MetalSharp-Wine-x86_64.app` (Rosetta) in `/Applications` or `~/Applications`.
  Perfect Sync looks for initialized prefixes in `~/Games`, `~/.wine`, and the
  `WINEPREFIX` passed to Perfect Sync. For a custom prefix, select the game under
  its `drive_c` manually. If multiple engines are available, choose **Run with**
  during setup or in **Settings → Game sources**.

Close the store and game before changing Wine engines. Perfect Sync starts the
Windows Steam client in the selected prefix if needed. Epic launches use
EpicGamesStarter. The BepInEx override applies to the game launch, not Steam.

## Release workflow

`.github/workflows/release.yml` accepts either:

- a pushed existing tag matching `v*`; or
- a manual dispatch whose required `tag` input names an existing tag.

Validation fetches the tag with full history, requires it to be exactly
`v${package.json.version}`, and verifies that the Tauri version and every Cargo
workspace package version match. Cargo metadata, Clippy, and workspace tests all use
the checked-in lockfile. The validation job resolves the tag's peeled commit once and
all four build jobs check out that immutable SHA. It also performs a frozen frontend
dependency install, production npm and RustSec advisory audits, frontend type-check and
production build, Rust formatting and Clippy checks, and the full all-features workspace
test suite using Rust 1.94.0.

After validation the workflow creates a draft release, not a prerelease. The build
matrix packages Windows x64, Linux x64, macOS x64 and macOS arm64 at the same commit.
Every build host runs the locked all-features workspace tests before bundling.

The publish job requires an MSI, an NSIS setup EXE, a DEB, an RPM, an AppImage and two
DMGs. It also checks for the Windows and Linux updater signatures, both signed macOS
update archives and `latest.json`. For all four platforms the manifest must list a
signature, the expected version and a download URL referring to an uploaded asset.
The job fetches the tag again and checks its commit before publishing the release.

## Signing, runtime downloads, and updates

- **Windows:** packages are unsigned. SmartScreen may show **Windows protected your
  PC**; after independently confirming the download, use **More info → Run anyway**.
  Warning-free distribution requires Authenticode signing.
- **macOS:** `bundle.macOS.signingIdentity` is `-`, so packages are ad-hoc signed.
  CI verifies bundle consistency, but there is no Developer ID identity or Apple
  notarization. Gatekeeper can still block the download. After independently confirming
  it, a user may need:

  ```sh
  xattr -dr com.apple.quarantine "/Applications/Perfect Sync.app"
  ```

- **BepInEx:** setup downloads a bounded loader package at runtime, caches it per build
  and game architecture under the application-data directory, and retains a previously
  verified working cache if an online refresh fails.
- **Application updates:** the installed app checks the configured release feed.
  The user chooses when to install and restart. The updater checks the signature
  using the configured public key. This is separate from OS code signing. The app
  checks for active managed game sessions before downloading and before installing.
  A local build without a release signing key is not a signed updater artifact.
