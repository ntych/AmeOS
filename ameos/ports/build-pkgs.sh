#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Validate, stage, and build native FreeBSD `.pkg` packages for AmeOS components
# (`ameos-themes`, `ameos-base`, `ameos-loader`, `ameos-desktop`) using `pkg create`.
#
# Usage:
#   sh ameos/ports/build-pkgs.sh [--plan | --validate | --stage-only | --build]
#       [--outdir DIR] [--packages LIST] [--version VER] [--abi ABI]
#       [--loader-bin PATH] [--desktop-bin PATH] [--pkg-repo] [--sign-key PATH]
#
# Modes:
#   --plan             Print package plan without writing files (default).
#   --validate         Validate manifests, plists, and checked-in source assets.
#   --stage-only       Render +MANIFEST files and staging roots under --outdir.
#   --build            Stage and invoke FreeBSD `pkg create` (and optional `pkg repo`).
#
# Options:
#   --outdir DIR       Output directory for staged trees and `.pkg` archives.
#   --packages LIST    Comma-separated subset: ameos-themes,ameos-base,ameos-loader,ameos-desktop.
#   --version VER      Override package version (no '-' allowed; default derived from profile).
#   --abi ABI          Override FreeBSD pkg ABI (default: PKG_ABI from desktop-amd64.conf).
#   --loader-bin PATH  Path to compiled `ame-loader` binary.
#   --desktop-bin PATH Path to compiled `amede` binary.
#   --pkg-repo         Run `pkg repo` in --outdir after creating `.pkg` archives.
#   --sign-key PATH    Optional signing key path passed to `pkg repo` (requires --pkg-repo).
#   -h, --help         Show this help.
set -eu
export LC_ALL=C

fail() { printf 'build-pkgs: %s\n' "$*" >&2; exit 1; }

usage() {
    sed -n '3,/^set -eu/{ /^set -eu/d; s/^# \{0,1\}//; p; }' "$0"
}

escape_sed_repl() {
    printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/[&|]/\\&/g'
}

scriptdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
root=$(CDPATH= cd -- "$scriptdir/../.." && pwd -P)
ports_dir="$root/ameos/ports"
profile_conf="$root/ameos/profiles/desktop-amd64.conf"

[ -f "$profile_conf" ] || fail "profile not found: $profile_conf"
# shellcheck source=/dev/null
. "$profile_conf"

# FreeBSD pkg versions cannot contain '-' (reserved as name-version delimiter).
default_version=$(printf '%s' "${AMEOS_VERSION:-0.3}" | tr '-' '.')
default_abi="${PKG_ABI:-FreeBSD:16:amd64}"

mode=plan
outdir=
pkg_list=ameos-themes,ameos-base,ameos-loader,ameos-desktop
pkg_version=$default_version
pkg_abi=$default_abi
loader_bin=
desktop_bin=
build_repo=no
sign_key=

while [ "$#" -gt 0 ]; do
    case "$1" in
    --plan) mode=plan; shift ;;
    --validate) mode=validate; shift ;;
    --stage-only) mode=stage; shift ;;
    --build) mode=build; shift ;;
    --pkg-repo) build_repo=yes; shift ;;
    --outdir|--packages|--version|--abi|--loader-bin|--desktop-bin|--sign-key)
        [ "$#" -ge 2 ] && [ -n "$2" ] || fail "missing value for $1"
        case "$1" in
        --outdir) outdir=$2 ;;
        --packages) pkg_list=$2 ;;
        --version) pkg_version=$2 ;;
        --abi) pkg_abi=$2 ;;
        --loader-bin) loader_bin=$2 ;;
        --desktop-bin) desktop_bin=$2 ;;
        --sign-key) sign_key=$2 ;;
        esac
        shift 2
        ;;
    -h|--help) usage; exit 0 ;;
    *) fail "unknown argument: $1" ;;
    esac
done

case "$pkg_version" in
''|*-*|*[!A-Za-z0-9._+,]*) fail "invalid FreeBSD pkg --version (must not contain '-'): $pkg_version" ;;
esac
case "$pkg_abi" in
''|*[!A-Za-z0-9:._*-]*) fail "invalid --abi: $pkg_abi" ;;
esac
if [ -n "$sign_key" ] && [ "$build_repo" != yes ]; then
    fail '--sign-key requires --pkg-repo'
fi

# Validate requested package list (strict allowlist, no duplicates).
selected_pkgs=
old_ifs=$IFS
IFS=,
for pkg in $pkg_list; do
    case "$pkg" in
    ameos-themes|ameos-base|ameos-loader|ameos-desktop) ;;
    *) IFS=$old_ifs; fail "unknown package: $pkg (expected ameos-themes, ameos-base, ameos-loader, ameos-desktop)" ;;
    esac
    case " $selected_pkgs " in
    *" $pkg "*) continue ;;
    esac
    selected_pkgs="${selected_pkgs:+$selected_pkgs }$pkg"
done
IFS=$old_ifs
[ -n "$selected_pkgs" ] || fail 'no packages selected'

render_manifest() {
    src_manifest=$1
    dest_manifest=$2
    sed_ver=$(escape_sed_repl "$pkg_version")
    sed_abi=$(escape_sed_repl "$pkg_abi")
    sed \
        -e "s|@PKG_VERSION@|$sed_ver|g" \
        -e "s|@PKG_ABI@|$sed_abi|g" \
        "$src_manifest" > "$dest_manifest"
    if grep -q '@[A-Z0-9_][A-Z0-9_]*@' "$dest_manifest"; then
        fail "unresolved @TOKEN@ left in $dest_manifest"
    fi
}

install_file() {
    src_file=$1
    dest_file=$2
    file_mode=$3
    [ -f "$src_file" ] || fail "missing source asset: $src_file"
    mkdir -p "$(dirname "$dest_file")"
    cp "$src_file" "$dest_file"
    chmod "$file_mode" "$dest_file"
}

validate_recipe() {
    pkg=$1
    manifest_in="$ports_dir/$pkg/MANIFEST.in"
    plist="$ports_dir/$pkg/pkg-plist"
    [ -f "$manifest_in" ] || fail "missing manifest template: $manifest_in"
    [ -f "$plist" ] || fail "missing plist: $plist"
    grep -q "^name: \"$pkg\"\$" "$manifest_in" || fail "$manifest_in name mismatch for $pkg"
    grep -q '^prefix: "/usr/local"$' "$manifest_in" || fail "$manifest_in missing /usr/local prefix"
    grep -q '^licenses: \["BSD2CLAUSE"\]$' "$manifest_in" || fail "$manifest_in missing BSD2CLAUSE license"
    [ -s "$plist" ] || fail "empty plist: $plist"

    case "$pkg" in
    ameos-themes)
        for t in amaterasu sakura oled; do
            [ -f "$root/ameos/themes/$t.theme" ] || fail "missing canonical theme: ameos/themes/$t.theme"
        done
        ;;
    ameos-base)
        for rel in \
            ameos/overlay/usr/local/sbin/ame-be \
            ameos/overlay/usr/local/bin/ame-net \
            ameos/overlay/usr/local/bin/ame-update \
            ameos/overlay/usr/local/bin/ameos-hw-report; do
            [ -f "$root/$rel" ] || fail "missing base asset: $rel"
        done
        ;;
    ameos-loader)
        [ -f "$root/ameos/overlay/etc/rc.d/ame-loader" ] || fail 'missing overlay/etc/rc.d/ame-loader'
        ;;
    ameos-desktop)
        for rel in \
            ameos/overlay/usr/local/bin/amede-session \
            ameos/overlay/usr/local/bin/ame-notify \
            ameos/overlay/usr/local/bin/ame-theme \
            ameos/overlay/usr/local/bin/ame-locale \
            ameos/overlay/usr/local/bin/ame-display \
            ameos/overlay/usr/local/bin/ameos-setup-user \
            ameos/overlay/usr/local/share/wayland-sessions/amede.desktop \
            ameos/overlay/etc/xdg/wayfire/wayfire-amede.ini \
            ameos/overlay/etc/xdg/foot/foot.ini; do
            [ -f "$root/$rel" ] || fail "missing desktop asset: $rel"
        done
        ;;
    esac
}

verify_staged_plist() {
    pkg=$1
    stage_root=$2
    plist="$ports_dir/$pkg/pkg-plist"
    while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in
        ''|'#'*) continue ;;
        @'('*')'*) entry=${line#*) } ;;
        *) entry=$line ;;
        esac
        case "$entry" in
        /*) target="$stage_root$entry" ;;
        *) target="$stage_root/usr/local/$entry" ;;
        esac
        [ -f "$target" ] || fail "$pkg: staged file missing for plist entry: $entry ($target)"
    done < "$plist"
}

stage_package() {
    pkg=$1
    pkg_work="$outdir/stage/$pkg"
    stage_root="$pkg_work/root"
    rm -rf "$pkg_work"
    mkdir -p "$stage_root"

    render_manifest "$ports_dir/$pkg/MANIFEST.in" "$pkg_work/+MANIFEST"
    cp "$ports_dir/$pkg/pkg-plist" "$pkg_work/pkg-plist"

    case "$pkg" in
    ameos-themes)
        for t in amaterasu sakura oled; do
            install_file "$root/ameos/themes/$t.theme" \
                "$stage_root/usr/local/share/ameos/themes/$t.theme" 644
        done
        ;;
    ameos-base)
        install_file "$root/ameos/overlay/usr/local/sbin/ame-be" \
            "$stage_root/usr/local/sbin/ame-be" 755
        for tool in ame-net ame-update ameos-hw-report; do
            install_file "$root/ameos/overlay/usr/local/bin/$tool" \
                "$stage_root/usr/local/bin/$tool" 755
        done
        ;;
    ameos-loader)
        bin=${loader_bin:-$root/ameos/target/release/ame-loader}
        [ -f "$bin" ] || fail "ame-loader binary not found at $bin (build with build-loader.sh or pass --loader-bin)"
        install_file "$bin" "$stage_root/usr/local/sbin/ame-loader" 755
        install_file "$root/ameos/overlay/etc/rc.d/ame-loader" "$stage_root/etc/rc.d/ame-loader" 755
        ;;
    ameos-desktop)
        bin=${desktop_bin:-$root/ameos/target/release/amede}
        [ -f "$bin" ] || fail "amede binary not found at $bin (build with build-desktop.sh or pass --desktop-bin)"
        install_file "$bin" "$stage_root/usr/local/bin/amede" 755
        for tool in amede-session ame-notify ame-theme ame-locale ame-display ameos-setup-user; do
            install_file "$root/ameos/overlay/usr/local/bin/$tool" "$stage_root/usr/local/bin/$tool" 755
        done
        install_file "$root/ameos/overlay/usr/local/share/wayland-sessions/amede.desktop" \
            "$stage_root/usr/local/share/wayland-sessions/amede.desktop" 644
        install_file "$root/ameos/overlay/etc/xdg/wayfire/wayfire-amede.ini" \
            "$stage_root/etc/xdg/wayfire/wayfire-amede.ini" 644
        install_file "$root/ameos/overlay/etc/xdg/foot/foot.ini" \
            "$stage_root/etc/xdg/foot/foot.ini" 644
        ;;
    esac

    verify_staged_plist "$pkg" "$stage_root"
}

if [ "$mode" = plan ]; then
    printf 'AmeOS FreeBSD package build plan\n'
    printf '  Version:  %s\n' "$pkg_version"
    printf '  ABI:      %s\n' "$pkg_abi"
    printf '  Packages: %s\n' "$selected_pkgs"
    for pkg in $selected_pkgs; do
        validate_recipe "$pkg"
        entries=$(grep -Evc '^[[:space:]]*($|#)' "$ports_dir/$pkg/pkg-plist")
        printf '  - %s (%s files)\n' "$pkg" "$entries"
    done
    printf 'Plan only: use --validate, --stage-only --outdir DIR, or --build --outdir DIR.\n'
    exit 0
fi

if [ "$mode" = validate ]; then
    tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/ameos-ports-validate.XXXXXX")
    trap 'rm -rf "$tmp_dir"' EXIT INT TERM
    for pkg in $selected_pkgs; do
        validate_recipe "$pkg"
        render_manifest "$ports_dir/$pkg/MANIFEST.in" "$tmp_dir/$pkg.+MANIFEST"
        printf 'build-pkgs: valid recipe: %s (%s)\n' "$pkg" "$pkg_version"
    done
    exit 0
fi

[ -n "$outdir" ] || fail "--outdir is required for --$mode"
mkdir -p "$outdir"

for pkg in $selected_pkgs; do
    validate_recipe "$pkg"
    stage_package "$pkg"
    printf 'build-pkgs: staged %s -> %s/stage/%s\n' "$pkg" "$outdir" "$pkg"
done

if [ "$mode" = stage ]; then
    printf 'build-pkgs: staging complete (no pkg create invoked).\n'
    exit 0
fi

# ── Native FreeBSD `pkg create` ───────────────────────────────────────────────
pkg_bin=${AMEOS_PKG_BIN:-pkg}
command -v "$pkg_bin" >/dev/null 2>&1 || fail "pkg tool not found: $pkg_bin (required for --build)"

mkdir -p "$outdir/packages"
for pkg in $selected_pkgs; do
    pkg_work="$outdir/stage/$pkg"
    "$pkg_bin" create \
        -M "$pkg_work/+MANIFEST" \
        -p "$pkg_work/pkg-plist" \
        -r "$pkg_work/root" \
        -o "$outdir/packages"
    printf 'build-pkgs: created %s-%s.pkg in %s/packages\n' "$pkg" "$pkg_version" "$outdir"
done

if [ "$build_repo" = yes ]; then
    if [ -n "$sign_key" ]; then
        [ -f "$sign_key" ] || fail "signing key not found: $sign_key"
        "$pkg_bin" repo "$outdir/packages" "$sign_key"
    else
        "$pkg_bin" repo "$outdir/packages"
    fi
    printf 'build-pkgs: generated pkg repository metadata in %s/packages\n' "$outdir"
fi
