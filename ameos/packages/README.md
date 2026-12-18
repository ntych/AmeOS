# AmeOS package manifests

Package manifests define the explicit set of official FreeBSD packages installed
for profiles with `WITH_PACKAGES=yes`. Console profiles (`base-amd64`,
`compact-amd64`, `v0.2-b-amd64`) never use package manifests and remain strictly
offline and package-free.

## `desktop-amd64.pkglist`

Contains Wayfire, Wayland, `seatd`, Mesa/XWayland, Foot and Cyrillic/Latin font
packages (`dejavu`, `liberation-fonts-ttf`).

## `i18n-ja.pkglist`

Optional Japanese CJK font and Wayland IME manifest (`noto-jp`, `fcitx5`,
`fcitx5-configtool`, `fcitx5-gtk3`, `fcitx5-gtk4`, `fcitx5-qt6`,
`ja-fcitx5-anthy`) using official FreeBSD `pkg` names.
Validate and install with `--manifest ameos/packages/i18n-ja.pkglist`:

```sh
sh ameos/scripts/check-desktop-packages.sh --manifest ameos/packages/i18n-ja.pkglist
sh ameos/scripts/install-desktop-packages.sh --manifest ameos/packages/i18n-ja.pkglist --apply
```

### 1. Validate manifest and staging plan (any POSIX host, offline)

```sh
sh ameos/scripts/check-desktop-packages.sh
sh ameos/scripts/stage-desktop-packages.sh --plan
sh ameos/scripts/install-desktop-packages.sh --dry-run
```

### 2. Automatic build-time staging and ISO/USB integration (`build-release.sh`)

When building `--profile desktop-amd64`, `ameos/scripts/build-release.sh`:

1. Stages `pkg`, every package in `desktop-amd64.pkglist`, and all transitive
   dependencies into an isolated offline `pkg` repository via
   `ameos/scripts/stage-desktop-packages.sh` (using `INSTALL_AS_USER=yes` and a
   temporary `REPOS_DIR`/`PKG_DBDIR` so the host is never modified).
2. Embeds the rendered desktop overlay (`overlay.tar`), the staged offline
   repository (`/usr/ameos/packages/`), the manifest/installer script, and the
   FreeBSD `bsdinstall` hook (`/usr/libexec/bsdinstall/local.post-configure`)
   directly into `disc1.iso` and `memstick.img` (with `METALOG` `root:wheel`
   entries under `NO_ROOT`).
3. During installation with `bsdinstall`, `local.post-configure` automatically
   applies `overlay.tar` into the target root, bootstraps `pkg` offline inside
   the target chroot, installs all desktop packages from the on-disc offline
   repository without needing network access, and enables `seatd` in
   `/etc/rc.conf.d/seatd`.

To build a desktop ISO completely offline using a pre-staged package directory
or without bundling `.pkg` archives:

```sh
# Pre-staged offline package repo (zero network during release build)
sh ameos/scripts/stage-desktop-packages.sh --profile desktop-amd64 --destdir /var/tmp/ameos-pkgs
sh ameos/scripts/build-release.sh --profile desktop-amd64 --packages-dir /var/tmp/ameos-pkgs --workdir /var/tmp/ameos-desktop-001

# Offline desktop media without bundled .pkg archives (overlay + post-boot helper)
sh ameos/scripts/build-release.sh --profile desktop-amd64 --no-stage-packages --workdir /var/tmp/ameos-desktop-002

# Also compile and bundle ame-loader and amede binaries into overlay.tar
sh ameos/scripts/build-release.sh --profile desktop-amd64 --with-rust-bins --workdir /var/tmp/ameos-desktop-003
```

### 3. Manual / post-boot installation on a prepared FreeBSD system

```sh
# Read-only plan
sh ameos/scripts/install-desktop-packages.sh --dry-run

# Online installation from the configured official FreeBSD repository
sh ameos/scripts/install-desktop-packages.sh --apply

# Offline installation from a staged repository into / or a mounted target /mnt
sh ameos/scripts/install-desktop-packages.sh --apply --repo-dir /usr/ameos/packages --rootdir /mnt
```

`--apply` is the only mode that mutates packages and requires native FreeBSD.
