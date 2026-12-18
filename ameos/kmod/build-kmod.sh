#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Plan, compile `#![no_std]` Rust kernel objects (`x86_64-unknown-none`,
# `-C code-model=kernel`), and link native FreeBSD `.ko` KLD modules for
# AmeOS's Rust kernel drivers (`ame-null`, `ame-backlight`, `ame-led`,
# `ame-coretemp`).
#
# Usage:
#   sh ameos/kmod/build-kmod.sh [--plan | --build-obj | --build-ko]
#       [--modules LIST] [--outdir DIR] [--sysdir DIR] [--rustc PATH]
#
# Modes:
#   --plan            Print KLD build plan and validate sources (default).
#   --build-obj       Compile kernel-mode ELF64 `.o` objects via rustc (any OS).
#   --build-ko        Compile and link native FreeBSD `.ko` modules via bsd.kmod.mk.
#
# Options:
#   --modules LIST    Comma-separated subset: ame-null,ame-backlight,ame-led,ame-coretemp.
#   --outdir DIR      Output directory for `.o` / `.ko` artifacts (required for --build-*).
#   --sysdir DIR      FreeBSD `sys/` tree path (default: <repo>/sys or /usr/src/sys).
#   --rustc PATH      Override rustc executable (default: ${AMEOS_RUSTC_BIN:-rustc}).
#   -h, --help        Show this help.
set -eu
export LC_ALL=C

fail() { printf 'build-kmod: %s\n' "$*" >&2; exit 1; }

usage() {
    sed -n '3,/^set -eu/{ /^set -eu/d; s/^# \{0,1\}//; p; }' "$0"
}

scriptdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
root=$(CDPATH= cd -- "$scriptdir/../.." && pwd -P)

mode=plan
modules_csv=ame-null,ame-backlight,ame-led,ame-coretemp
outdir=
sysdir=
rustc_bin=${AMEOS_RUSTC_BIN:-rustc}
rust_target=${AMEOS_KMOD_TARGET:-x86_64-unknown-none}

while [ "$#" -gt 0 ]; do
    case "$1" in
    --plan) mode=plan; shift ;;
    --build-obj) mode=build-obj; shift ;;
    --build-ko) mode=build-ko; shift ;;
    --modules|--outdir|--sysdir|--rustc)
        [ "$#" -ge 2 ] && [ -n "$2" ] || fail "missing value for $1"
        case "$1" in
        --modules) modules_csv=$2 ;;
        --outdir) outdir=$2 ;;
        --sysdir) sysdir=$2 ;;
        --rustc) rustc_bin=$2 ;;
        esac
        shift 2
        ;;
    -h|--help) usage; exit 0 ;;
    *) fail "unknown argument: $1" ;;
    esac
done

selected=
old_ifs=$IFS
IFS=,
for m in $modules_csv; do
    case "$m" in
    ame-null|ame-backlight|ame-led|ame-coretemp) ;;
    *) IFS=$old_ifs; fail "unknown kmod module: $m (expected ame-null, ame-backlight, ame-led, ame-coretemp)" ;;
    esac
    case " $selected " in
    *" $m "*) continue ;;
    esac
    selected="${selected:+$selected }$m"
done
IFS=$old_ifs
[ -n "$selected" ] || fail 'no modules selected'

kmod_c_name() {
    printf '%s' "$1" | tr '-' '_'
}

validate_module() {
    m=$1
    cname=$(kmod_c_name "$m")
    mdir="$scriptdir/$m"
    [ -f "$mdir/Cargo.toml" ] || fail "missing $mdir/Cargo.toml"
    [ -f "$mdir/src/lib.rs" ] || fail "missing $mdir/src/lib.rs"
    [ -f "$mdir/${cname}_shim.c" ] || fail "missing $mdir/${cname}_shim.c"
    [ -f "$mdir/Makefile" ] || fail "missing $mdir/Makefile"
}

for m in $selected; do
    validate_module "$m"
done

if [ "$mode" = plan ]; then
    printf 'AmeOS Rust KLD build plan\n'
    printf '  Target:  %s (soft-float, -C code-model=kernel, no-redzone, panic=abort)\n' "$rust_target"
    printf '  Modules: %s\n' "$selected"
    for m in $selected; do
        cname=$(kmod_c_name "$m")
        printf '  - %s -> %s_rs.o + %s_shim.c -> %s.ko\n' "$m" "$cname" "$cname" "$cname"
    done
    printf 'Plan only: use --build-obj --outdir DIR or --build-ko --outdir DIR.\n'
    exit 0
fi

[ -n "$outdir" ] || fail "--outdir is required for --$mode"
command -v "$rustc_bin" >/dev/null 2>&1 || fail "rustc not found: $rustc_bin"

mkdir -p "$outdir"
outdir_abs=$(CDPATH= cd -- "$outdir" && pwd -P)

build_rust_obj() {
    m=$1
    dest_obj=$2
    src_rs="$scriptdir/$m/src/lib.rs"
    "$rustc_bin" \
        --target "$rust_target" \
        --crate-type=lib \
        --emit=obj \
        --edition=2021 \
        -O \
        -C panic=abort \
        -C code-model=kernel \
        -C relocation-model=static \
        -C force-unwind-tables=no \
        -C llvm-args=-disable-memcpy-idiom \
        -C llvm-args=-max-store-memcpy=256 \
        -C llvm-args=-max-store-memset=256 \
        --cfg kmod \
        "$src_rs" \
        -o "$dest_obj"
}

if [ "$mode" = build-obj ]; then
    for m in $selected; do
        cname=$(kmod_c_name "$m")
        dest="$outdir_abs/${cname}_rs.o"
        build_rust_obj "$m" "$dest"
        printf 'build-kmod: built %s\n' "$dest"
    done
    exit 0
fi

# ── Native FreeBSD `.ko` link via `<bsd.kmod.mk>` ─────────────────────────────
[ "$(uname -s)" = FreeBSD ] || fail '--build-ko requires a native FreeBSD host (use --build-obj on other hosts)'
if [ -z "$sysdir" ]; then
    if [ -f "$root/sys/conf/kmod.mk" ]; then
        sysdir="$root/sys"
    elif [ -f /usr/src/sys/conf/kmod.mk ]; then
        sysdir=/usr/src/sys
    else
        fail 'FreeBSD kernel sources not found (pass --sysdir /path/to/sys)'
    fi
fi
[ -f "$sysdir/conf/kmod.mk" ] || fail "invalid --sysdir (conf/kmod.mk missing): $sysdir"
sysdir_abs=$(CDPATH= cd -- "$sysdir" && pwd -P)

for m in $selected; do
    cname=$(kmod_c_name "$m")
    mdir="$scriptdir/$m"
    work="$outdir_abs/work/$m"
    rm -rf "$work"
    mkdir -p "$work"
    (
        cd "$mdir"
        make MAKEOBJDIR="$work" SYSDIR="$sysdir_abs" RUSTC="$rustc_bin" RUST_TARGET="$rust_target"
    )
    [ -f "$work/${cname}.ko" ] || fail "make did not produce $work/${cname}.ko"
    cp "$work/${cname}.ko" "$outdir_abs/${cname}.ko"
    chmod 644 "$outdir_abs/${cname}.ko"
    printf 'build-kmod: built %s/%s.ko\n' "$outdir_abs" "$cname"
done
