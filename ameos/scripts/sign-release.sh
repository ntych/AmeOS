#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Sign and verify AmeOS release checksum manifests (CHECKSUM.SHA256 /
# CHECKSUM.SHA512) using FreeBSD/OpenBSD `signify(1)`.
#
# Usage:
#   sh ameos/scripts/sign-release.sh --plan [--artifacts-dir DIR]
#   sh ameos/scripts/sign-release.sh --keygen --seckey PATH --pubkey PATH [--comment TEXT]
#   sh ameos/scripts/sign-release.sh --sign --seckey PATH --artifacts-dir DIR
#   sh ameos/scripts/sign-release.sh --verify --pubkey PATH --artifacts-dir DIR
#
# Options:
#   --plan               Print signing/verification workflow without touching files.
#   --keygen             Generate a new unencrypted signify keypair (refuses overwrite).
#   --sign               Sign CHECKSUM.SHA256 (and CHECKSUM.SHA512 if present) with -S -e.
#   --verify             Verify signed checksum manifests and referenced files with -C.
#   --seckey PATH        Path to signify secret key (`.sec`).
#   --pubkey PATH        Path to signify public key (`.pub`).
#   --artifacts-dir DIR  Directory containing release media and CHECKSUM.SHA{256,512}.
#   --comment TEXT       Key comment for --keygen (default: "AmeOS release signing key").
#   -h, --help           Show this help.
set -eu
export LC_ALL=C

fail() { printf 'sign-release: %s\n' "$*" >&2; exit 1; }

usage() {
    sed -n '3,/^set -eu/{ /^set -eu/d; s/^# \{0,1\}//; p; }' "$0"
}

signify_bin=${AMEOS_SIGNIFY_BIN:-signify}
mode=
seckey=
pubkey=
artifacts_dir=
comment='AmeOS release signing key'

while [ "$#" -gt 0 ]; do
    case "$1" in
    --plan|--keygen|--sign|--verify)
        [ -z "$mode" ] || fail "only one mode may be specified (--plan/--keygen/--sign/--verify)"
        mode=${1#--}
        shift
        ;;
    --seckey|--pubkey|--artifacts-dir|--comment)
        [ "$#" -ge 2 ] && [ -n "$2" ] || fail "missing value for $1"
        case "$1" in
        --seckey) seckey=$2 ;;
        --pubkey) pubkey=$2 ;;
        --artifacts-dir) artifacts_dir=$2 ;;
        --comment) comment=$2 ;;
        esac
        shift 2
        ;;
    -h|--help) usage; exit 0 ;;
    *) fail "unknown argument: $1" ;;
    esac
done

[ -n "$mode" ] || mode=plan

require_signify() {
    command -v "$signify_bin" >/dev/null 2>&1 ||
        fail "signify tool not found ($signify_bin); install security/signify on FreeBSD"
}

tmp_sig=
cleanup() {
    if [ -n "$tmp_sig" ]; then
        rm -f "$tmp_sig"
    fi
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

case "$mode" in
plan)
    printf 'AmeOS release signing plan (signify)\n'
    printf '  Tool:           %s\n' "$signify_bin"
    printf '  Manifests:      CHECKSUM.SHA256 -> CHECKSUM.SHA256.sig (embedded -S -e)\n'
    printf '                  CHECKSUM.SHA512 -> CHECKSUM.SHA512.sig (when present)\n'
    printf '  Verification:   signify -C -p <pubkey> -x CHECKSUM.SHA256.sig\n'
    [ -z "$artifacts_dir" ] || printf '  Artifacts dir:  %s\n' "$artifacts_dir"
    printf 'Plan only: use --keygen, --sign, or --verify.\n'
    exit 0
    ;;

keygen)
    [ -n "$seckey" ] || fail '--keygen requires --seckey PATH'
    [ -n "$pubkey" ] || fail '--keygen requires --pubkey PATH'
    case "$comment" in
    *[[:cntrl:]]*) fail 'invalid --comment (control characters not allowed)' ;;
    esac
    [ ! -e "$seckey" ] && [ ! -L "$seckey" ] || fail "secret key already exists: $seckey"
    [ ! -e "$pubkey" ] && [ ! -L "$pubkey" ] || fail "public key already exists: $pubkey"
    require_signify
    mkdir -p "$(dirname "$seckey")" "$(dirname "$pubkey")"
    # Keep secret key restricted to owner (0600) from creation.
    (
        umask 077
        "$signify_bin" -G -n -c "$comment" -p "$pubkey" -s "$seckey"
    )
    chmod 644 "$pubkey"
    printf 'sign-release: generated keypair (%s, %s)\n' "$seckey" "$pubkey"
    ;;

sign)
    [ -n "$seckey" ] || fail '--sign requires --seckey PATH'
    [ -n "$artifacts_dir" ] || fail '--sign requires --artifacts-dir DIR'
    [ -f "$seckey" ] || fail "secret key not found: $seckey"
    [ -d "$artifacts_dir" ] || fail "artifacts directory not found: $artifacts_dir"
    [ -s "$artifacts_dir/CHECKSUM.SHA256" ] || fail "missing or empty CHECKSUM.SHA256 in $artifacts_dir"
    require_signify

    sign_one() {
        manifest=$1
        sig="${manifest}.sig"
        tmp_sig=$(mktemp "${artifacts_dir}/.sign-release.XXXXXX")
        "$signify_bin" -S -e -s "$seckey" -m "$manifest" -x "$tmp_sig"
        chmod 644 "$tmp_sig"
        mv -f "$tmp_sig" "$sig"
        tmp_sig=
        printf 'sign-release: signed %s\n' "$sig"
    }

    sign_one "$artifacts_dir/CHECKSUM.SHA256"
    if [ -s "$artifacts_dir/CHECKSUM.SHA512" ]; then
        sign_one "$artifacts_dir/CHECKSUM.SHA512"
    fi
    ;;

verify)
    [ -n "$pubkey" ] || fail '--verify requires --pubkey PATH'
    [ -n "$artifacts_dir" ] || fail '--verify requires --artifacts-dir DIR'
    [ -f "$pubkey" ] || fail "public key not found: $pubkey"
    [ -d "$artifacts_dir" ] || fail "artifacts directory not found: $artifacts_dir"
    [ -s "$artifacts_dir/CHECKSUM.SHA256.sig" ] || fail "missing CHECKSUM.SHA256.sig in $artifacts_dir"
    require_signify

    pub_abs=$(CDPATH= cd -- "$(dirname -- "$pubkey")" && pwd -P)/$(basename -- "$pubkey")
    (
        cd "$artifacts_dir"
        "$signify_bin" -C -p "$pub_abs" -x CHECKSUM.SHA256.sig
        if [ -s CHECKSUM.SHA512.sig ]; then
            "$signify_bin" -C -p "$pub_abs" -x CHECKSUM.SHA512.sig
        fi
    )
    printf 'sign-release: verified signatures and artifact checksums in %s\n' "$artifacts_dir"
    ;;
esac
