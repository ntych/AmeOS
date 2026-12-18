# AmeOS overlay

Files here are installed on top of the FreeBSD base system by
`ameos/scripts/apply-overlay.sh`, which substitutes `@TOKEN@` placeholders
and filters desktop-only files based on the selected build profile.

## Available tokens

| Token | Value |
|---|---|
| `@AMEOS_VERSION@` | `AMEOS_VERSION` from the build profile (e.g. `0.2-b`, `0.3-dev`) |
| `@AMEOS_VARIANT@` | `"Desktop"` when `WITH_PACKAGES=yes`, otherwise `"Console"` |
| `@AMEOS_VARIANT_ID@` | `"desktop"` when `WITH_PACKAGES=yes`, otherwise `"console"` |
| `@SOURCE_COMMIT@` | `--commit` value, `$AMEOS_SOURCE_COMMIT`, or `HEAD` commit SHA |
| `@FREEBSD_REVISION@` | `REVISION` from `sys/conf/newvers.sh` (e.g. `16.0`) |
| `@FREEBSD_BRANCH@` | `BRANCH` from `sys/conf/newvers.sh` (e.g. `CURRENT`) |
| `@PKG_ABI@` | `PKG_ABI` from package-enabled profiles (e.g. `FreeBSD:16:amd64`) |
| `@PKG_REPO_BRANCH@` | `PKG_REPO_BRANCH` from package-enabled profiles (e.g. `latest`) |

## Current files

| Overlay path | Profiles | Purpose |
|---|---|---|
| `boot/loader.conf.local` | All | FreeBSD loader branding, 5s autoboot delay, ZFS load defaults |
| `etc/os-release` | All | Standard `os-release` identification including `VARIANT`/`BUILD_ID` |
| `etc/motd.template` | All | Login message rendered at boot |
| `etc/rc.conf.local` | All | Default AmeOS rc settings (`hostname`, `zfs_enable`, optional `ame_loader_*`) |
| `etc/rc.d/ame-loader` | All | `rc.d` service script for the interactive `ame-loader` boot menu |
| `usr/local/sbin/ame-be` | All | Safe ZFS Boot Environment snapshot/rollback/prune wrapper around `bectl(8)` (kept identical to `ameos/scripts/ame-be`) |
| `usr/local/bin/ame-net` | All | FreeBSD network, DHCP, DNS, and safe `wpa_supplicant` Wi-Fi CLI (kept identical to `ameos/scripts/ame-net`) |
| `usr/local/bin/ame-update` | All | Safe transactional FreeBSD `pkg upgrade` + automatic pre-update ZFS BE snapshot/rollback & `signify` verifier (kept identical to `ameos/scripts/ame-update`) |
| `usr/local/bin/ameos-hw-report` | All | Redacted Markdown hardware validation report collector (kept identical to `ameos/scripts/ameos-hw-report`) |
| `usr/local/sbin/ame-loader` | Built separately | **Not stored in git**: compile & install on FreeBSD via `sh ameos/scripts/build-loader.sh --destdir <root>` |
| `etc/pkg/AmeOS.conf` | `WITH_PACKAGES=yes` only | Official FreeBSD `pkg` repository configuration for desktop profiles |
| `etc/xdg/foot/foot.ini` | `WITH_PACKAGES=yes` only | System default `foot` terminal configuration (Amaterasu palette) |
| `etc/xdg/wayfire/wayfire-amede.ini` | `WITH_PACKAGES=yes` only | System default Wayfire configuration launching AmeDE (with themed decorations and `us,ru` layout) |
| `usr/local/bin/amede-session` | `WITH_PACKAGES=yes` only | Wayfire/AmeDE Wayland session launcher with safe `locale.env`/Fcitx5 support (kept identical to `ameos/desktop/session/amede-session`) |
| `usr/local/bin/ame-notify` | `WITH_PACKAGES=yes` only | Atomic CLI notifier for AmeDE's `amede-notify.d/` drop-in spool (kept identical to `ameos/scripts/ame-notify`) |
| `usr/local/bin/ame-theme` | `WITH_PACKAGES=yes` only | Theme switcher and `AmeDE`/`foot`/`Wayfire` synchronizer (kept identical to `ameos/scripts/ame-theme`) |
| `usr/local/bin/ame-locale` | `WITH_PACKAGES=yes` only | RU/EN/JA locale, Wayfire keyboard layout, and Fcitx5 IME manager (kept identical to `ameos/scripts/ame-locale`) |
| `usr/local/bin/ame-display` | `WITH_PACKAGES=yes` only | Wayfire monitor, multi-output layout, and fractional HiDPI scale CLI (kept identical to `ameos/scripts/ame-display`) |
| `usr/local/bin/ameos-setup-user` | `WITH_PACKAGES=yes` only | First-run desktop user onboarding wizard (`video` group, theme, locale, passcode; kept identical to `ameos/scripts/ameos-setup-user`) |
| `usr/local/share/ameos/themes/*.theme` | `WITH_PACKAGES=yes` only | Unified AmeOS theme token files (`amaterasu`, `sakura`, `oled`, kept identical to `ameos/themes/*.theme`) |
| `usr/local/share/wayland-sessions/amede.desktop` | `WITH_PACKAGES=yes` only | XDG Wayland session entry for display managers |

## Applying the overlay

```sh
# Dry-run — see what would be installed for a profile
sh ameos/scripts/apply-overlay.sh \
    --profile v0.2-b-amd64 \
    --destdir /path/to/staged/root \
    --dry-run

# Real install onto a staged root (console or desktop)
sh ameos/scripts/apply-overlay.sh \
    --profile desktop-amd64 \
    --destdir /path/to/staged/root
```

During full release builds, `ameos/scripts/build-release.sh` renders the
profile's overlay with `--commit <HEAD>` into `$workdir/overlay` and archives
it as `artifacts/<release>-overlay.tar` alongside the checksummed release media.

`apply-overlay.sh` is safe to run repeatedly; each run atomically replaces the
destination file (write to temp, then `mv`). Text files get `@TOKEN@`
substitution; binary files (any file containing a NUL byte) are copied
verbatim so they are never altered by `sed`.

## Rules for new files

- Use `@TOKEN@` for any value that varies by build, profile, or commit.
- Keep file paths identical to their intended location under `/`.
- Avoid overriding security-sensitive files (`/etc/master.passwd`, etc.).
- User-editable configuration files must be installed as defaults only —
  upgrading the overlay must not overwrite user changes.
