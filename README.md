<div align="center">

<img src="docs/assets/logo-mark.svg" width="96" alt="">

# Perfect Sync

**Set up modded Among Us once. Share the exact mod versions with your lobby.**

[**Download Perfect Sync**](https://github.com/artriy/Perfect-Sync/releases/latest) · [First launch](#first-launch) · [Play with friends](#play-with-friends) · [Build](BUILD.md) · [Changelog](CHANGELOG.md)

<img src="docs/assets/profiles.png" width="100%" alt="An example Perfect Sync profile with a game source, mod versions, on and off controls, and separate modded and vanilla launch options">

</div>

Perfect Sync gives each profile a separate copy of the game. Switch between mod sets without swapping DLLs or editing your original installation. Share a code with friends, or check exactly what a host is asking you to install before joining.

> [!NOTE]
> Perfect Sync is an **experimental**, unofficial fan project. It is not affiliated with, endorsed by or sponsored by Innersloth LLC. Among Us is a trademark of Innersloth LLC. Use mods only in private, modded lobbies. Follow the [Among Us mod policy](https://www.innersloth.com/among-us-mod-policy/).

## Download

Use [the latest release](https://github.com/artriy/Perfect-Sync/releases/latest) for your computer. You need your own working Windows copy of Among Us, including when playing through a compatibility layer.

| Computer | Package | Game runtime |
| --- | --- | --- |
| Windows 10 or 11, x64 | `x64-setup.exe` or `.msi` | Steam, Epic, Microsoft Store / Game Pass or a manual source |
| Linux x86_64 or Steam Deck | `.AppImage`, `.deb` or `.rpm` | Steam or Flatpak Steam with Proton, Wine or Bottles |
| Mac with Apple Silicon | `aarch64.dmg` | CrossOver, Whisky or Wine |
| Mac with Intel | `x64.dmg` | CrossOver, Whisky or Wine |

Windows is the primary target. Linux and macOS game launches are experimental. Install the native manager for your system, not the Windows manager inside Wine. [Platform limits and CrossOver setup](#platform-support)

Windows installers are unsigned, so SmartScreen may warn you. On macOS, drag the app into Applications. The app is ad-hoc signed, not Apple-notarized. Only open a package if you trust its source.

> [!IMPORTANT]
> **Updating?** Close the game, finish any edits and use **Install & restart** in Perfect Sync. If the update check fails, retry or install the release over the existing version. Back up your profiles first. A full uninstall with the Windows setup EXE removes local settings, profiles and managed game data.

## First launch

1. **Choose your game.** Select a detected installation or the original folder containing `Among Us.exe`. Confirm the store, build, architecture and runtime. Setup rejects known loader files in the original game. Reserve space for one full copy per profile and a temporary copy during rebuilds.
2. **Set up a profile.** Choose a loader or record just the game. Each profile remembers its own source. Add other installations in **Settings > Game sources**.
3. **Open Add mod.** Search by mod or author. Combine category, trust, profile status and who needs the mod. **Install** adds a trusted recommendation and required dependencies. Use **Versions** to pick a specific file, or select several mods and choose **Review selection**. You can also add a GitHub URL or a local DLL.
4. **Prepare and launch.** Turn mods on or off, then prepare the profile. Perfect Sync verifies the copy before publishing it. Launch the profile or choose **Play vanilla** for a separate unmodded copy. **Stop** targets the selected profile. Check the game menu to confirm the plugins loaded.

<details>
<summary><strong>Browse the catalog and settings</strong></summary>

![Example catalog with combined search filters, trust labels and install actions](docs/assets/catalog.png)

Release dates and downloads come from a dated GitHub snapshot. Counts cover all files in the latest stable release, not unique players. Entries without release data sort last.

![Perfect Sync settings showing the sections for game sources, lobby defaults, storage and support](docs/assets/settings.png)

</details>

## Play with friends

**Hosting:** Open **Share lobby**. Send a `PERFECT-` code or web link to your group. Personal additions and local DLLs stay on your device. For a regular Discord message, use **Web link**, not the bot format.

**Joining:** Open the link or paste the code into **Join lobby**. Check the destination game, repositories, release tags, files and map IDs. Review any personal additions separately. Applying the same code again refreshes its lobby profile for that installation. Choosing a different game creates a separate profile.

A valid code checks for corruption. It does not prove that the mods are safe. Mods run native code on your computer.

## Mod source classifications

| Label | What to check |
| --- | --- |
| **Trusted** | Catalog metadata has been curated. This is not a publisher signature or code review. |
| **Community** | A listed mod outside the curated tier. Review the chosen release and files. |
| **Flagged / Unverified** | An unknown repository, file or lobby mod. Explicit approval is required. Install only if you trust the source. |

## Storage locations

Perfect Sync keeps small user state separate from large managed game data:

| Data | Windows location |
| --- | --- |
| Settings, profiles, and catalog overrides | `%APPDATA%\Perfect-Sync\` |
| A profile's owned DLLs and mutable BepInEx configuration | `%APPDATA%\Perfect-Sync\profiles\<profile-id>\BepInEx\` |
| Source manifests and history | `%LOCALAPPDATA%\Perfect-Sync\managed-games\sources\records\` |
| Each runnable profile workspace | `%LOCALAPPDATA%\Perfect-Sync\managed-games\workspace\<profile-id>\current\` |
| Downloaded package caches | `%APPDATA%\Perfect-Sync\cache\` |

A verified, unchanged workspace can launch while the original drive is disconnected. Building or repairing it needs the original files. If Among Us updates, keep your old profile and create one for the new build. Perfect Sync does not download older game builds. Store clients may limit simultaneous sessions.

To move storage, close your games and choose an empty folder in Settings. Perfect
Sync copies and verifies the source records, profile workspaces and package caches
before switching locations. Custom storage uses `<selected-folder>\managed-games\`
and `<selected-folder>\cache\`. Profiles and settings stay under `%APPDATA%`.

If storage is unavailable, reconnect the drive at its original path and retry.
Do not delete the settings file or copy a different game over a managed workspace.
An interrupted move or an unassigned older workspace can leave both copies on disk.
Back up both folders before resolving a conflict. Reconnect the original game drives
and restart to retry migration. Do not discard old bases or an unassigned vanilla
copy until you have checked every profile.

## Build from source

See [BUILD.md](BUILD.md). The Windows NSIS quick path is:

```sh
pnpm install --frozen-lockfile
pnpm run build:exe
```

Linux and macOS use the target-specific `pnpm tauri build --target ...` commands in
the build guide.

Stack: Tauri 2, React 19, TypeScript, Vite, Tailwind v4, with a Rust core crate.

## Platform support

Android, iOS, BSD, ChromeOS, Linux ARM64 and Windows ARM64 are not supported.
The release checks build the packages and run the workspace tests on each host.
They cannot verify every storefront, mod combination or game launch on real hardware.

For CrossOver, install and sign in to Steam or Epic in the same bottle as the game.
Start the unmodified game there once. Select its original `Among Us.exe` folder in
Perfect Sync. Keep the bottle’s graphics settings. If startup times out, check the
store prompt, close the game in that bottle, and retry. GameHub containers are not a
supported launch path. The Windows game's architecture comes from its executable,
not the CPU running the Mac app.

## Security and ownership

Mods are native code loaded inside the game. Perfect Sync requires HTTPS. Within one
install operation it checks the downloaded asset against the size and any SHA-256
digest supplied by the release metadata fetched for that operation, and ZIP extraction
enforces strict entry, path, per-file, and expanded-size limits. These controls detect
corruption, truncated/replaced assets, path traversal, and some metadata/asset
time-of-check/time-of-use races. They are **integrity checks, not authenticity**:
metadata and downloads are not publisher-signed, and a compromised source can replace
both. Only the **Trusted** catalog metadata tier is curated. Unknown direct
repositories/assets and lobby mods require explicit confirmation; trust the source and
the person sharing a lobby code.

The Epic launch helper is a special case: Perfect Sync pins the HTTPS archive's size and
SHA-256, requires an exact one-file ZIP shape, and verifies the extracted executable's
size and SHA-256 before publishing or reusing it.

An optional GitHub token is stored in the host OS credential service (Windows
Credential Manager, macOS Keychain, or Linux Secret Service), sent only to allowlisted
GitHub HTTPS hosts, and never returned to the frontend. A legacy token found in
`settings.json` is migrated to the OS keyring and scrubbed from the settings file.

During synchronization, an ownership marker limits replacement/removal to
Perfect Sync-managed plugin DLLs. Unmanaged DLLs are detected recursively before
publication and must be imported into the selected profile, moved transactionally to
`BepInEx/.perfectsync-quarantine`, or explicitly deleted after confirmation. They are
never removed silently. Name collisions fail instead of overwriting user files.
Replacement of previously owned DLLs is deliberate when changing profiles or versions.

Diagnostic logging is optional. Open **Settings > Support** to refresh the support
snapshot. It omits raw game logs and personal profile details. Inspect the folder
for older files before sharing it. A separate game log export filters known paths and
credentials, but third-party plugins can write other private text. Review that file
before sending it to anyone.

## Credits

Built on [BepInEx](https://github.com/BepInEx/BepInEx). Type set in
[Space Grotesk](https://github.com/floriankarsten/space-grotesk) and
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono). Mods are created by their
respective authors and downloaded at runtime under their own licenses. Full third-party
notices are in [NOTICE](NOTICE).

## License

Released under the [MIT License](LICENSE).
