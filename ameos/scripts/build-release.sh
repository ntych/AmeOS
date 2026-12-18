#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Build a committed source snapshot using the upstream release Makefile.
set -eu

fail()
{
	printf 'ameos: %s\n' "$*" >&2
	exit 1
}

usage()
{
	cat <<'EOF'
Usage: sh ameos/scripts/build-release.sh [--plan|--check] [--profile NAME] [--jobs N]
           [--packages-dir DIR | --no-stage-packages] [--with-rust-bins]
           [--sign-key PATH] --workdir /new/path

  --plan               Show inputs and stages without creating files (any POSIX host).
  --check              Check native FreeBSD tools and resources without building.
  --profile            base-amd64 (default), compact-amd64, v0.2-b-amd64 or desktop-amd64.
  --jobs N             Parallel build jobs; default: 2.
  --packages-dir DIR   Use a pre-staged offline package repo directory (desktop profiles only).
  --no-stage-packages  Skip fetching pkg archives during a desktop build (offline media).
  --with-rust-bins     Compile and bundle ame-loader (and amede on desktop) into overlay.tar.
  --sign-key PATH      Sign CHECKSUM.SHA256/SHA512 with signify(1) using secret key PATH.
  --workdir            New, absolute directory outside the source checkout.
  --help               Show this help.

Builds on native FreeBSD/amd64 as the current user, using NO_ROOT staging.
The checkout must be clean for a build. Console profiles perform no network fetches.
EOF
}

plan=no
check=no
profile=base-amd64
jobs=2
workdir=
packages_dir=
no_stage_packages=no
with_rust_bins=no
sign_key=
while [ "$#" -gt 0 ]; do
	case "$1" in
	--plan) plan=yes; shift ;;
	--check) check=yes; shift ;;
	--no-stage-packages) no_stage_packages=yes; shift ;;
	--with-rust-bins) with_rust_bins=yes; shift ;;
	--jobs|--workdir|--profile|--packages-dir|--sign-key)
		[ "$#" -ge 2 ] || fail "missing value for $1"
		case "$1" in
		--jobs) jobs=$2 ;;
		--workdir) workdir=$2 ;;
		--profile) profile=$2 ;;
		--packages-dir) packages_dir=$2 ;;
		--sign-key)
			[ -n "$2" ] || fail 'missing value for --sign-key'
			sign_key=$2
			;;
		esac
		shift 2
		;;
	--help) usage; exit 0 ;;
	*) fail "unknown argument: $1" ;;
	esac
done
[ "$plan:$check" != yes:yes ] || fail '--plan and --check are mutually exclusive'
[ -z "$packages_dir" ] || [ "$no_stage_packages" = no ] || fail '--packages-dir and --no-stage-packages are mutually exclusive'
case "$profile" in base-amd64|compact-amd64|v0.2-b-amd64|desktop-amd64) ;; *) fail 'unknown build profile' ;; esac

case "$jobs" in ''|*[!0-9]*|0|0*) fail '--jobs must be a positive integer' ;; esac
case "$workdir" in
/*) ;;
*) fail '--workdir must be an absolute path' ;;
esac
# Upstream release recipes contain unquoted paths. Restrict inputs accordingly.
case "$workdir" in
*[!a-zA-Z0-9_./-]*|*/../*|*/./*|*/..|*/.|*/|*//*)
	fail '--workdir must use simple path components without a trailing slash' ;;
esac
[ ! -e "$workdir" ] && [ ! -L "$workdir" ] || fail 'workdir already exists'
parent=$(dirname "$workdir")
[ -d "$parent" ] || fail 'workdir parent must already exist'
parent=$(cd "$parent" && pwd -P)
workdir="$parent/$(basename "$workdir")"
case "$workdir" in
*[!a-zA-Z0-9_./-]*) fail 'resolved workdir contains unsupported characters' ;;
esac

scriptdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
root=$(CDPATH= cd -- "$scriptdir/../.." && pwd -P)
case "$root" in *[!a-zA-Z0-9_./-]*) fail 'source path must not contain spaces or shell metacharacters' ;; esac
case "$workdir/" in "$root/"*) fail 'workdir must be outside the source checkout' ;; esac
command -v git >/dev/null 2>&1 || fail 'git is required'
[ "$(git -C "$root" rev-parse --show-prefix)" = '' ] || fail 'expected a repository root'

if [ -n "$sign_key" ]; then
	case "$sign_key" in
	/*) ;;
	*) fail '--sign-key must be an absolute path' ;;
	esac
	case "$sign_key" in
	*[!a-zA-Z0-9_./-]*|*/../*|*/./*|*/..|*/.|*/|*//*)
		fail '--sign-key must use simple path components' ;;
	esac
	[ -f "$sign_key" ] || fail "signing key not found: $sign_key"
	sign_key_dir=$(cd "$(dirname "$sign_key")" && pwd -P)
	sign_key="$sign_key_dir/$(basename "$sign_key")"
	case "$sign_key" in
	"$root/"*|"$workdir/"*) fail '--sign-key must be stored outside the source checkout and workdir' ;;
	esac
fi

base=$(cat "$root/ameos/base-revision")
case "$base" in ''|*[!0-9a-f]*) fail 'invalid base revision' ;; esac
[ "${#base}" -eq 40 ] || fail 'base revision must be a full Git SHA-1'
commit=$(git -C "$root" rev-parse --verify 'HEAD^{commit}')
git -C "$root" merge-base --is-ancestor "$base" "$commit" || fail 'pinned base is not an ancestor of HEAD'
epoch=$(git -C "$root" show -s --format=%ct "$commit")

# Profiles are trusted source files reviewed with the rest of this repository.
. "$root/ameos/profiles/$profile.conf"
[ "$TARGET:$TARGET_ARCH:$KERNCONF" = 'amd64:amd64:GENERIC' ] || fail 'unsupported target profile'
case "$AMEOS_VERSION" in ''|*[!a-zA-Z0-9.-]*) fail 'invalid AmeOS version' ;; esac
# WITH_PACKAGES is optional; console profiles leave it unset.
with_packages="${WITH_PACKAGES:-no}"
pkg_abi="${PKG_ABI:-}"
pkg_repo_branch="${PKG_REPO_BRANCH:-}"
pkg_manifest="$root/ameos/packages/$profile.pkglist"
if [ "$with_packages" = yes ]; then
	[ -n "$pkg_abi" ]         || fail 'desktop profile requires PKG_ABI'
	[ -n "$pkg_repo_branch" ] || fail 'desktop profile requires PKG_REPO_BRANCH'
	[ -f "$pkg_manifest" ]    || fail "desktop profile requires package manifest: $pkg_manifest"
	case "$pkg_abi" in *[!A-Za-z0-9:._-]*) fail "invalid PKG_ABI: $pkg_abi" ;; esac
	case "$pkg_repo_branch" in *[!A-Za-z0-9._-]*) fail "invalid PKG_REPO_BRANCH: $pkg_repo_branch" ;; esac
	# Validate manifest entries upfront (reject empty manifests and option-like names).
	manifest_count=0
	while IFS= read -r mline || [ -n "$mline" ]; do
		case "$mline" in
		''|[[:space:]]*|'#'*) continue ;;
		esac
		case "$mline" in
		-*|*[!A-Za-z0-9+_.-]*) fail "invalid package name in $pkg_manifest: $mline" ;;
		esac
		manifest_count=$((manifest_count + 1))
	done < "$pkg_manifest"
	[ "$manifest_count" -gt 0 ] || fail "package manifest is empty: $pkg_manifest"
	if [ -n "$packages_dir" ]; then
		case "$packages_dir" in
		/*) ;;
		*) fail '--packages-dir must be an absolute path' ;;
		esac
		case "$packages_dir" in
		*[!a-zA-Z0-9_./-]*|*/../*|*/./*|*/..|*/.|*//*)
			fail '--packages-dir must use simple path components' ;;
		esac
		while [ "$packages_dir" != / ] && [ "${packages_dir%/}" != "$packages_dir" ]; do
			packages_dir=${packages_dir%/}
		done
		[ -d "$packages_dir" ] || fail "pre-staged package repo directory not found: $packages_dir"
		packages_dir=$(cd "$packages_dir" && pwd -P)
		if [ -n "$sign_key" ]; then
			case "$sign_key" in
			"$packages_dir/"*) fail '--sign-key must not reside inside --packages-dir (offline media would embed the private key)' ;;
			esac
		fi
		sh "$root/ameos/scripts/stage-desktop-packages.sh" \
			--verify --profile "$profile" --destdir "$packages_dir" >/dev/null
	fi
else
	[ -z "$packages_dir" ] || fail '--packages-dir is only valid for desktop profiles (WITH_PACKAGES=yes)'
	[ "$no_stage_packages" = no ] || fail '--no-stage-packages is only valid for desktop profiles (WITH_PACKAGES=yes)'
fi

version_file="$root/sys/conf/newvers.sh"
freebsd_type=$(sed -n 's/^TYPE="\([^"]*\)"$/\1/p' "$version_file")
freebsd_revision=$(sed -n 's/^REVISION="\([^"]*\)"$/\1/p' "$version_file")
freebsd_branch=$(sed -n 's/^BRANCH="\([^"]*\)"$/\1/p' "$version_file")
[ "$freebsd_type" = FreeBSD ] || fail 'unexpected base system type'
case "$freebsd_revision" in ''|*[!0-9.]*) fail 'invalid FreeBSD revision' ;; esac
case "$freebsd_branch" in ''|*[!a-zA-Z0-9._-]*) fail 'invalid FreeBSD branch' ;; esac
release="AmeOS-${AMEOS_VERSION}-${TARGET_ARCH}"
dirty=$(git -C "$root" status --porcelain --untracked-files=normal)

if [ "$with_packages" = yes ]; then
	if [ "$no_stage_packages" = yes ]; then
		pkg_stage_desc='disabled (--no-stage-packages; post-install applies overlay only)'
	elif [ -n "$packages_dir" ]; then
		pkg_stage_desc="pre-staged offline repo ($packages_dir)"
	else
		pkg_stage_desc='stage via stage-desktop-packages.sh (embedded in disc1/memstick)'
	fi
	cat <<EOF
Profile: $profile
Source repository: https://github.com/ntych/AmeOS
Pinned FreeBSD base: $base
Source snapshot: $commit
Source date epoch: $epoch
Target/kernel: $TARGET/$TARGET_ARCH/$KERNCONF
Base system version: $freebsd_type $freebsd_revision-$freebsd_branch
Release filename prefix: $release
Overlay: ameos/overlay/ applied via apply-overlay.sh
Packages: FreeBSD official pkg  ABI=$pkg_abi  branch=$pkg_repo_branch
Package manifest: ameos/packages/$profile.pkglist
Package staging: $pkg_stage_desc
Post-install hook: /usr/libexec/bsdinstall/local.post-configure (embedded in disc1/memstick)
Work directory: $workdir
Artifacts: $workdir/artifacts
Jobs: $jobs
Stages: snapshot -> buildworld -> buildkernel -> overlay -> stage packages -> release (disc1 + media) -> install artifacts
Ports/pkgbase: disabled
Host installation: none; release install uses DESTDIR
EOF
else
	cat <<EOF
Profile: $profile
Source repository: https://github.com/ntych/AmeOS
Pinned FreeBSD base: $base
Source snapshot: $commit
Source date epoch: $epoch
Target/kernel: $TARGET/$TARGET_ARCH/$KERNCONF
Base system version: $freebsd_type $freebsd_revision-$freebsd_branch
Release filename prefix: $release
Overlay: ameos/overlay/ applied via apply-overlay.sh
Work directory: $workdir
Artifacts: $workdir/artifacts
Jobs: $jobs
Stages: snapshot -> buildworld -> buildkernel -> release -> install artifacts -> apply overlay
External packages/ports/pkgbase: disabled
Host installation: none; release install uses DESTDIR
EOF
fi
if [ "$with_rust_bins" = yes ]; then
	printf '%s\n' 'Rust binaries: enabled (--with-rust-bins)'
fi
if [ -n "$sign_key" ]; then
	printf 'Release signing: enabled (signify key: %s)\n' "$sign_key"
fi
if [ -n "$dirty" ]; then
	if [ "$plan" = yes ]; then
		printf '%s\n' 'NOTE: checkout has uncommitted files; commit them before building.'
	else
		fail 'checkout is dirty; commit reviewed changes before building'
	fi
fi
[ "$plan" = no ] || exit 0

[ "$(uname -s)" = FreeBSD ] || fail 'full release builds require native FreeBSD'
[ "$(uname -m)" = amd64 ] || fail 'this profile requires an amd64 host'
for tool in make tar sha256 sha512 makefs mkimg etdump df awk sysctl swapinfo; do
	command -v "$tool" >/dev/null 2>&1 || fail "missing host tool: $tool"
done
if [ "$with_packages" = yes ]; then
	command -v mtree >/dev/null 2>&1 || fail 'missing host tool: mtree'
	if [ "$no_stage_packages" = no ] && [ -z "$packages_dir" ]; then
		command -v pkg >/dev/null 2>&1 || fail 'missing host tool: pkg (or pass --packages-dir / --no-stage-packages)'
		pkg -N >/dev/null 2>&1 || fail 'pkg is not bootstrapped on this build host; run pkg bootstrap first or pass --packages-dir / --no-stage-packages'
	fi
fi
if [ "$with_rust_bins" = yes ]; then
	command -v cargo >/dev/null 2>&1 || fail 'missing host tool: cargo (required by --with-rust-bins)'
fi
if [ -n "$sign_key" ]; then
	command -v "${AMEOS_SIGNIFY_BIN:-signify}" >/dev/null 2>&1 || fail 'missing host tool: signify (required by --sign-key)'
fi

check_space()
{
	available_mib=$(df -Pk "$parent" | awk 'END { print int($4 / 1024) }')
	case "$available_mib" in ''|*[!0-9]*) fail 'cannot determine free disk space' ;; esac
	[ "$available_mib" -ge 2048 ] || fail 'less than 2048 MiB free; refusing to start the next stage'
}
check_space
memory_mib=$(sysctl -n hw.physmem | awk '{ print int($1 / 1048576) }')
swap_mib=$(swapinfo -k | awk 'NR > 1 { total += $2 } END { print int(total / 1024) }')
printf 'Host resources: %s MiB disk free, %s MiB RAM, %s MiB swap\n' "$available_mib" "$memory_mib" "$swap_mib"
if [ "$memory_mib" -lt 4096 ] && [ "$swap_mib" -eq 0 ]; then
	printf '%s\n' 'WARNING: little RAM and no swap; compilation can fail from memory exhaustion.' >&2
fi
printf '%s\n' 'Resource checks are prerequisites, not a guarantee that a full build fits.'
[ "$check" = no ] || exit 0
# Do not inherit make overrides from a developer shell.
unset MAKEFLAGS MFLAGS MAKEOBJDIRPREFIX MAKEOBJDIR DESTDIR SRCCONF __MAKE_CONF BRANCH_OVERRIDE
export LC_ALL=C TZ=UTC
SOURCE_DATE_EPOCH=$epoch
export SOURCE_DATE_EPOCH
umask 022

# mkdir is deliberately non-recursive: an existing build is never reused.
mkdir "$workdir"
mkdir "$workdir/src" "$workdir/obj" "$workdir/artifacts"
git -C "$root" archive --format=tar --output="$workdir/source.tar" "$commit"
tar -xf "$workdir/source.tar" -C "$workdir/src"
# The original committed checkout remains available for recreating this archive.
rm -f "$workdir/source.tar"
src="$workdir/src"
export MAKEOBJDIRPREFIX="$workdir/obj"

staged_packages=no
if [ "$with_packages" = yes ] && [ "$no_stage_packages" = no ]; then
	staged_packages=yes
fi

cat > "$workdir/artifacts/BUILD-INFO.txt" <<EOF
profile=$profile
ameos_version=$AMEOS_VERSION
source_commit=$commit
freebsd_base=$base
freebsd_version=$freebsd_revision-$freebsd_branch
source_date_epoch=$epoch
host=$(uname -srmp)
jobs=$jobs
with_packages=$with_packages
pkg_abi=$pkg_abi
pkg_repo_branch=$pkg_repo_branch
staged_packages=$staged_packages
rust_bins=$with_rust_bins
EOF
cp "$src/ameos/profiles/$profile.conf" "$workdir/artifacts/"
cp "$src/ameos/profiles/$profile.src.conf" "$workdir/artifacts/"

build_make()
{
	make -C "$src" -j "$jobs" __MAKE_CONF=/dev/null \
	    SRCCONF="$src/ameos/profiles/$profile.src.conf" \
	    TARGET="$TARGET" TARGET_ARCH="$TARGET_ARCH" KERNCONF="$KERNCONF" \
	    SOURCE_DATE_EPOCH="$epoch" "$@"
}
release_make()
{
	# Always disable upstream ports, pkgbase, and upstream release/Makefile pkg
	# installs: AmeOS stages and embeds its own validated desktop package repo.
	make -C "$src/release" __MAKE_CONF=/dev/null \
	    SRCCONF="$src/ameos/profiles/$profile.src.conf" \
	    TARGET="$TARGET" TARGET_ARCH="$TARGET_ARCH" KERNCONF="$KERNCONF" \
	    SOURCE_DATE_EPOCH="$epoch" PKG_TIMESTAMP="$epoch" \
	    NOSRC=yes NOPORTS=yes NOPKG=yes NOPKGBASE=yes \
	    WITH_DVD= WITH_VMIMAGES= WITH_CLOUDWARE= WITH_OCIIMAGES= \
	    WITH_COMPRESSED_IMAGES= WITH_COMPRESSED_VMIMAGES= \
	    TYPE="$freebsd_type" REVISION="$freebsd_revision" BRANCH="$freebsd_branch" \
	    NO_ROOT=yes WITHOUT_QEMU=yes OSRELEASE="$release" "$@"
}

stage_overlay()
{
	printf 'Applying overlay; log: %s/overlay.log\n' "$workdir"
	check_space
	mkdir "$workdir/overlay"
	sh "$src/ameos/scripts/apply-overlay.sh" \
		--profile "$profile" \
		--commit "$commit" \
		--destdir "$workdir/overlay" > "$workdir/overlay.log" 2>&1
	if [ "$with_rust_bins" = yes ]; then
		printf 'Building Rust binaries into overlay; log: %s/rust-bins.log\n' "$workdir"
		rust_offline_flag=
		# Console profiles and desktop builds using --no-stage-packages or
		# --packages-dir are documented offline builds: never fetch from crates.io.
		if [ "$with_packages" != yes ] || [ "$no_stage_packages" = yes ] || [ -n "$packages_dir" ]; then
			rust_offline_flag=--offline
		fi
		sh "$src/ameos/scripts/build-loader.sh" $rust_offline_flag \
			--destdir "$workdir/overlay" > "$workdir/rust-bins.log" 2>&1
		if [ "$with_packages" = yes ]; then
			sh "$src/ameos/scripts/build-desktop.sh" $rust_offline_flag \
				--destdir "$workdir/overlay" >> "$workdir/rust-bins.log" 2>&1
		fi
	fi
	# Normalize archive ownership to root:wheel (0:0) so extracting the overlay
	# tarball as root never assigns system directories to the unprivileged builder.
	overlay_tar="$workdir/artifacts/$release-overlay.tar"
	tar_ver=$(tar --version 2>/dev/null || true)
	case "$tar_ver" in
	*bsdtar*)
		if tar --help 2>&1 | grep -q -- '--mtime'; then
			tar --uid 0 --gid 0 --uname root --gname wheel --mtime "@$epoch" \
				-cf "$overlay_tar" -C "$workdir/overlay" .
		else
			tar --uid 0 --gid 0 --uname root --gname wheel \
				-cf "$overlay_tar" -C "$workdir/overlay" .
		fi
		;;
	*GNU*)
		tar --owner=0 --group=0 --numeric-owner --mtime="@$epoch" \
			-cf "$overlay_tar" -C "$workdir/overlay" .
		;;
	*)
		fail 'unsupported tar implementation; cannot normalize overlay archive ownership'
		;;
	esac
	[ -s "$overlay_tar" ] || fail 'missing overlay archive'
}

# Redirect each stage directly: failures cannot be hidden by a tee pipeline.
printf 'Building world; log: %s/buildworld.log\n' "$workdir"
check_space
build_make buildworld > "$workdir/buildworld.log" 2>&1
printf 'Building kernel; log: %s/buildkernel.log\n' "$workdir"
check_space
build_make buildkernel > "$workdir/buildkernel.log" 2>&1

if [ "$with_packages" = yes ]; then
	stage_overlay

	if [ "$staged_packages" = yes ]; then
		printf 'Staging desktop packages; log: %s/packages.log\n' "$workdir"
		check_space
		mkdir "$workdir/packages"
		if [ -n "$packages_dir" ]; then
			printf 'Copying pre-staged package repository from %s\n' "$packages_dir" > "$workdir/packages.log"
			tar -cf - -C "$packages_dir" . | tar -xf - -C "$workdir/packages"
		else
			sh "$src/ameos/scripts/stage-desktop-packages.sh" \
				--profile "$profile" \
				--destdir "$workdir/packages" > "$workdir/packages.log" 2>&1
		fi
		sh "$src/ameos/scripts/stage-desktop-packages.sh" \
			--verify --profile "$profile" --destdir "$workdir/packages" >> "$workdir/packages.log" 2>&1
		if [ -f "$workdir/packages/PACKAGES-MANIFEST.txt" ]; then
			cp "$workdir/packages/PACKAGES-MANIFEST.txt" "$workdir/artifacts/PACKAGES-MANIFEST.txt"
		fi
	fi

	printf 'Creating desktop release media; log: %s/release.log\n' "$workdir"
	check_space
	release_make obj > "$workdir/release.log" 2>&1
	rel_obj=$(release_make -V .OBJDIR)
	case "$rel_obj/" in "$workdir/obj/"*) ;; *) fail "unexpected release object directory: $rel_obj" ;; esac
	release_make disc1 >> "$workdir/release.log" 2>&1
	[ -d "$rel_obj/disc1" ] && [ -f "$rel_obj/disc1/METALOG" ] || fail 'release disc1 staging tree or METALOG missing'

	# Embed the rendered overlay, offline pkg repository (when staged), package
	# manifest, installer script, and bsdinstall local.post-configure hook into
	# disc1 before packing disc1.iso and memstick.img.
	media_payload="$rel_obj/disc1/usr/ameos"
	mkdir -p "$media_payload" "$rel_obj/disc1/usr/libexec/bsdinstall"
	cp "$workdir/artifacts/$release-overlay.tar" "$media_payload/overlay.tar"
	chmod 644 "$media_payload/overlay.tar"
	cp "$src/ameos/scripts/install-desktop-packages.sh" "$media_payload/install-desktop-packages.sh"
	chmod 755 "$media_payload/install-desktop-packages.sh"
	cp "$src/ameos/packages/$profile.pkglist" "$media_payload/$profile.pkglist"
	chmod 644 "$media_payload/$profile.pkglist"
	cat > "$media_payload/profile.env" <<EOF
AMEOS_PROFILE=$profile
AMEOS_VERSION=$AMEOS_VERSION
PKG_ABI=$pkg_abi
PKG_REPO_BRANCH=$pkg_repo_branch
STAGED_PACKAGES=$staged_packages
EOF
	chmod 644 "$media_payload/profile.env"
	if [ "$staged_packages" = yes ]; then
		mkdir -p "$media_payload/packages"
		tar -cf - -C "$workdir/packages" . | tar -xf - -C "$media_payload/packages"
	fi
	cp "$src/ameos/scripts/bsdinstall-post-configure.sh" \
		"$rel_obj/disc1/usr/libexec/bsdinstall/local.post-configure"
	chmod 755 "$rel_obj/disc1/usr/libexec/bsdinstall/local.post-configure"

	mtree -c -p "$media_payload" > "$workdir/ameos-media.mtree.raw"
	mtree -C -k type,mode,link,size < "$workdir/ameos-media.mtree.raw" > "$workdir/ameos-media.mtree.spec"
	awk 'NF && $0 !~ /^#/ { sub(/^\./, "./usr/ameos"); print $0 " uname=root gname=wheel" }' \
		< "$workdir/ameos-media.mtree.spec" >> "$rel_obj/disc1/METALOG"
	printf '%s\n' './usr/libexec/bsdinstall/local.post-configure type=file uname=root gname=wheel mode=0755' \
		>> "$rel_obj/disc1/METALOG"
	rm -f "$workdir/ameos-media.mtree.raw" "$workdir/ameos-media.mtree.spec"
	touch "$rel_obj/disc1"

	check_space
	release_make release >> "$workdir/release.log" 2>&1
	check_space
	release_make install DESTDIR="$workdir/artifacts" > "$workdir/install.log" 2>&1
	[ -s "$workdir/artifacts/$release-disc1.iso" ] || fail 'missing disc1 ISO'
	[ -s "$workdir/artifacts/$release-memstick.img" ] || fail 'missing memstick image'
else
	printf 'Creating release media; log: %s/release.log\n' "$workdir"
	check_space
	release_make release > "$workdir/release.log" 2>&1
	check_space
	release_make install DESTDIR="$workdir/artifacts" > "$workdir/install.log" 2>&1
	# A successful command sequence must also produce the expected offline media.
	[ -s "$workdir/artifacts/$release-disc1.iso" ] || fail 'missing disc1 ISO'
	[ -s "$workdir/artifacts/$release-memstick.img" ] || fail 'missing memstick image'
	stage_overlay
fi

(
	cd "$workdir/artifacts"
	sha256 "$release"-* > CHECKSUM.SHA256
	sha512 "$release"-* > CHECKSUM.SHA512
)
if [ -n "$sign_key" ]; then
	sh "$src/ameos/scripts/sign-release.sh" --sign --seckey "$sign_key" --artifacts-dir "$workdir/artifacts"
fi
printf 'Release media created in %s/artifacts; boot testing is still required.\n' "$workdir"
