#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# FreeBSD bsdinstall local.post-configure hook for AmeOS desktop media.
#
# Invoked automatically by bsdinstall(8) after base extraction and system
# configuration with $1 set to the mounted target root ($BSDINSTALL_CHROOT,
# typically /mnt). Applies the rendered AmeOS overlay without clobbering
# user-chosen settings in /etc/rc.conf, installs staged offline desktop
# packages into the target system, and surfaces any failure visibly to the
# installer UI (since bsdinstall/scripts/auto ignores the hook's exit code).
set -eu

target="${1:-}"
if [ -z "$target" ] || [ ! -d "$target" ]; then
    printf 'ameos-post-configure: valid target root directory argument is required\n' >&2
    exit 1
fi
while [ "$target" != / ] && [ "${target%/}" != "$target" ]; do
    target=${target%/}
done
target_prefix="${target%/}"

media_dir="${AMEOS_MEDIA_DIR:-/usr/ameos}"
chroot_cmd="${AMEOS_CHROOT:-chroot}"
dialog_cmd="${AMEOS_DIALOG:-}"
if [ -z "$dialog_cmd" ] && command -v bsddialog >/dev/null 2>&1; then
    dialog_cmd=bsddialog
fi

log_dir="$target_prefix/var/log"
mkdir -p "$log_dir"
log_file="$log_dir/ameos-post-configure.log"
: > "$log_file"

tmp_overlay=
tmp_rc_local=
cleanup() {
    [ -z "$tmp_overlay" ] || rm -rf "$tmp_overlay"
    [ -z "$tmp_rc_local" ] || rm -f "$tmp_rc_local"
}
trap cleanup EXIT INT TERM

log() {
    printf 'ameos-post-configure: %s\n' "$*" | tee -a "$log_file"
}

report_failure() {
    reason=$1
    profile_hint=${2:-desktop-amd64}
    msg="AmeOS desktop post-install failed: ${reason}

Details were saved to /var/log/ameos-post-configure.log inside the installed system.

After rebooting (or from the Manual Configuration shell), you can inspect the log and retry desktop package installation with:
  sh /usr/local/share/ameos/install-desktop-packages.sh --apply --manifest /usr/local/share/ameos/${profile_hint}.pkglist"

    printf '\n=== AMEOS POST-CONFIGURE ERROR ===\n%s\n==================================\n' "$msg" >> "$log_file"
    printf '\n=== AMEOS POST-CONFIGURE ERROR ===\n%s\n==================================\n' "$msg" >&2

    # bsdinstall/scripts/auto ignores the exit code of local.post-configure, so
    # present an explicit blocking dialog when running interactively (or when
    # AMEOS_DIALOG is explicitly configured in tests).
    if [ -n "$dialog_cmd" ]; then
        if [ -n "${AMEOS_DIALOG:-}" ] || [ -t 0 ] || [ -t 1 ]; then
            "$dialog_cmd" --backtitle "AmeOS Installer" \
                --title "Desktop Setup Failed" \
                --msgbox "$msg" 0 0 || true
        fi
    fi
    exit 1
}

read_meta() {
    key=$1
    file=$2
    if [ -f "$file" ]; then
        sed -n "s/^${key}=//p" "$file" | head -n 1
    fi
}

# Check whether an rc.conf key is already assigned in target /etc/rc.conf.
rc_conf_has_key() {
    key=$1
    rc_conf="$target_prefix/etc/rc.conf"
    [ -f "$rc_conf" ] && grep -Eq "^[[:space:]]*${key}=" "$rc_conf"
}

# Merge overlay /etc/rc.conf.local onto an installed system without overriding
# user selections made during bsdinstall (hostname, services such as ntpd,
# filesystem choice such as ZFS, or any key explicitly written to /etc/rc.conf).
install_rc_conf_local_preserving_user() {
    src_local=$1
    dest_local="$target_prefix/etc/rc.conf.local"
    tmp_local="$dest_local.ameos-tmp"
    {
        printf '# AmeOS post-install defaults (filtered to preserve bsdinstall /etc/rc.conf choices)\n'
        while IFS= read -r line || [ -n "$line" ]; do
            case "$line" in
            ''|'#'*) continue ;;
            # Never override bsdinstall hostname, service, or ZFS selections.
            hostname=*|': "${hostname:='*|ntpd_enable=*|ntpd_flags=*|zfs_enable=*)
                continue
                ;;
            *=*)
                key="${line%%=*}"
                if rc_conf_has_key "$key"; then
                    continue
                fi
                printf '%s\n' "$line"
                ;;
            esac
        done < "$src_local"
        if ! rc_conf_has_key hostname; then
            printf ': "${hostname:=ameos}"\n'
        fi
    } > "$tmp_local"
    chmod 644 "$tmp_local"
    mv "$tmp_local" "$dest_local"
}

[ -d "$media_dir" ] || report_failure "AmeOS media payload directory not found: $media_dir"

profile=$(read_meta AMEOS_PROFILE "$media_dir/profile.env")
pkg_abi=$(read_meta PKG_ABI "$media_dir/profile.env")
staged=$(read_meta STAGED_PACKAGES "$media_dir/profile.env")
[ -n "$profile" ] || profile=desktop-amd64
case "$profile" in
*[!a-zA-Z0-9._-]*|*..*) report_failure "invalid profile in profile.env: $profile" ;;
esac

# 1. Apply the rendered AmeOS overlay into a staging dir first so we can merge
#    etc/rc.conf.local without overriding settings chosen during bsdinstall.
if [ -f "$media_dir/overlay.tar" ]; then
    log "applying AmeOS overlay to $target..."
    tmp_overlay=$(mktemp -d "${TMPDIR:-/tmp}/ameos-overlay-apply.XXXXXX")
    if ! tar -xf "$media_dir/overlay.tar" -C "$tmp_overlay" >> "$log_file" 2>&1; then
        report_failure "failed to extract $media_dir/overlay.tar" "$profile"
    fi
    overlay_rc_local=
    if [ -f "$tmp_overlay/etc/rc.conf.local" ]; then
        tmp_rc_local=$(mktemp "${TMPDIR:-/tmp}/ameos-rc-local.XXXXXX")
        mv "$tmp_overlay/etc/rc.conf.local" "$tmp_rc_local"
        overlay_rc_local="$tmp_rc_local"
    fi
    if ! ( tar -cf - -C "$tmp_overlay" . | tar -xf - -C "$target" ) >> "$log_file" 2>&1; then
        report_failure "failed to install overlay files into $target" "$profile"
    fi
    if [ -n "$overlay_rc_local" ]; then
        install_rc_conf_local_preserving_user "$overlay_rc_local"
        rm -f "$tmp_rc_local"
        tmp_rc_local=
    fi
    rm -rf "$tmp_overlay"
    tmp_overlay=
fi

# 2. Persist the manifest and installer helper on the target system so packages
#    can also be installed or repaired after reboot.
share_dir="$target_prefix/usr/local/share/ameos"
mkdir -p "$share_dir"
if [ -f "$media_dir/$profile.pkglist" ]; then
    cp "$media_dir/$profile.pkglist" "$share_dir/$profile.pkglist"
    chmod 644 "$share_dir/$profile.pkglist"
fi
if [ -f "$media_dir/install-desktop-packages.sh" ]; then
    cp "$media_dir/install-desktop-packages.sh" "$share_dir/install-desktop-packages.sh"
    chmod 755 "$share_dir/install-desktop-packages.sh"
fi

# 3. Install staged offline desktop packages into the target system if present.
if [ "${staged:-no}" = yes ] && [ -n "$pkg_abi" ] && [ -d "$media_dir/packages/$pkg_abi" ]; then
    [ -f "$media_dir/install-desktop-packages.sh" ] \
        || report_failure 'missing install-desktop-packages.sh on media' "$profile"
    [ -f "$media_dir/$profile.pkglist" ] \
        || report_failure "missing $profile.pkglist on media" "$profile"
    log "installing offline desktop packages ($pkg_abi) into $target..."
    if ! AMEOS_CHROOT="$chroot_cmd" sh "$media_dir/install-desktop-packages.sh" \
        --apply \
        --manifest "$media_dir/$profile.pkglist" \
        --repo-dir "$media_dir/packages" \
        --abi "$pkg_abi" \
        --rootdir "$target" >> "$log_file" 2>&1; then
        report_failure "offline desktop package installation failed (see /var/log/ameos-post-configure.log)" "$profile"
    fi

    # Enable seatd for Wayfire/wlroots DRM access without modifying user rc.conf.
    if [ -x "$target_prefix/usr/local/etc/rc.d/seatd" ]; then
        mkdir -p "$target_prefix/etc/rc.conf.d"
        printf 'seatd_enable="YES"\n' > "$target_prefix/etc/rc.conf.d/seatd"
        chmod 644 "$target_prefix/etc/rc.conf.d/seatd"
    fi
    log "desktop packages installed into $target."
else
    log "no offline package repo staged on media; skipping package install."
    log "after booting with network, run:"
    log "  sh /usr/local/share/ameos/install-desktop-packages.sh --apply --manifest /usr/local/share/ameos/${profile}.pkglist"
fi
