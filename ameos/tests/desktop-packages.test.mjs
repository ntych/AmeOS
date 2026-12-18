// SPDX-License-Identifier: BSD-2-Clause
// Tests for desktop package staging, offline/rootdir installation, bsdinstall
// post-configure hook, and build-desktop.sh. Runs on any POSIX host (or
// Windows with Git Bash) with fake pkg/chroot tools; no FreeBSD required.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-desktop-pkg-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

function run(args, options = {}) {
  const env = { ...process.env, ...options.env };
  if (process.platform === 'win32') {
    env.PATH = `/mingw64/bin:/usr/bin:/bin:${env.PATH}`;
  }
  const finalArgs = env.AMEOS_TEST_BIN
    ? ['-c', 'PATH="$AMEOS_TEST_BIN:$PATH"; export PATH; . "$0"', ...args]
    : args;
  const result = spawnSync(shell, finalArgs, {
    cwd: path.dirname(source), encoding: 'utf8', timeout: 30000, ...options, env,
  });
  if (result.error) throw result.error;
  assert.equal(result.signal, null, `process interrupted: ${result.stderr}`);
  return result;
}

function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok ${passed} - ${name}`);
}

try {
  const stageScript = posix(path.join(source, 'scripts/stage-desktop-packages.sh'));
  const installScript = posix(path.join(source, 'scripts/install-desktop-packages.sh'));
  const postScript = posix(path.join(source, 'scripts/bsdinstall-post-configure.sh'));
  const buildDesktopScript = posix(path.join(source, 'scripts/build-desktop.sh'));

  // ── POSIX shell syntax checks ──────────────────────────────────────────────
  check('all desktop integration scripts pass POSIX sh -n syntax check', () => {
    for (const s of [stageScript, installScript, postScript, buildDesktopScript]) {
      const r = run(['-n', s]);
      assert.equal(r.status, 0, `${s}: ${r.stderr}`);
    }
  });

  // ── Plan / dry-run / argument validation ───────────────────────────────────
  check('stage-desktop-packages.sh --plan validates desktop-amd64 without creating files', () => {
    const dest = path.join(temp, 'plan-only-dest');
    const r = run([stageScript, '--plan', '--profile', 'desktop-amd64', '--destdir', posix(dest)]);
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /ABI: FreeBSD:16:amd64/);
    assert.match(r.stdout, /wayfire/);
    assert.match(r.stdout, /seatd/);
    assert.match(r.stdout, /Plan only:/);
    assert.equal(fs.existsSync(dest), false);
  });

  check('stage-desktop-packages.sh rejects console profiles, traversal, and missing destdir', () => {
    let r = run([stageScript, '--plan', '--profile', 'base-amd64']);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /not a package-enabled profile/);

    r = run([stageScript, '--plan', '--profile', '../desktop-amd64']);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /invalid --profile/);

    r = run([stageScript, '--profile', 'desktop-amd64']);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /--destdir is required/);
  });

  check('build-desktop.sh --plan works on any POSIX host and rejects invalid destdir', () => {
    const r = run([buildDesktopScript, '--plan']);
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /cargo build --release --locked.*-p amede/);
    assert.match(r.stdout, /\/usr\/local\/bin\/amede/);

    const bad = run([buildDesktopScript, '--plan', '--destdir', 'relative/path']);
    assert.notEqual(bad.status, 0);
    assert.match(bad.stderr, /absolute path/);
  });

  check('install-desktop-packages.sh rejects malformed package names in manifest', () => {
    const badManifest = path.join(temp, 'bad.pkglist');
    fs.writeFileSync(badManifest, 'wayfire\nbad;pkg\n');
    const r = run([installScript, '--dry-run', '--manifest', posix(badManifest)]);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /invalid package name/);
  });

  // ── Simulated native FreeBSD staging with fake pkg ─────────────────────────
  // Windows NTFS forbids ':' in directory names, so on win32 run filesystem
  // staging checks against a fixture profile using a hyphenated ABI while
  // Linux/macOS/FreeBSD exercise the real FreeBSD:16:amd64 ABI directory.
  const testAbi = process.platform === 'win32' ? 'FreeBSD-16-amd64' : 'FreeBSD:16:amd64';
  const testRepoRoot = path.join(temp, 'fixture-repo');
  const stageExecScript = process.platform === 'win32'
    ? (() => {
      fs.mkdirSync(path.join(testRepoRoot, 'ameos/scripts'), { recursive: true });
      fs.mkdirSync(path.join(testRepoRoot, 'ameos/profiles'), { recursive: true });
      fs.mkdirSync(path.join(testRepoRoot, 'ameos/packages'), { recursive: true });
      fs.copyFileSync(path.join(source, 'scripts/stage-desktop-packages.sh'),
        path.join(testRepoRoot, 'ameos/scripts/stage-desktop-packages.sh'));
      fs.copyFileSync(path.join(source, 'packages/desktop-amd64.pkglist'),
        path.join(testRepoRoot, 'ameos/packages/desktop-amd64.pkglist'));
      fs.writeFileSync(path.join(testRepoRoot, 'ameos/profiles/desktop-amd64.conf'),
        `AMEOS_VERSION="0.3-dev"\nTARGET="amd64"\nTARGET_ARCH="amd64"\nKERNCONF="GENERIC"\nWITH_PACKAGES="yes"\nPKG_ABI="${testAbi}"\nPKG_REPO_BRANCH="latest"\n`);
      return posix(path.join(testRepoRoot, 'ameos/scripts/stage-desktop-packages.sh'));
    })()
    : stageScript;

  const bin = path.join(temp, 'bin');
  fs.mkdirSync(bin);
  function fakeTool(name, body) {
    const p = path.join(bin, name);
    fs.writeFileSync(p, `#!/bin/sh\nset -eu\n${body}\n`, { mode: 0o755 });
  }
  fakeTool('uname', 'case "${1:-}" in -s) echo FreeBSD ;; -m) echo amd64 ;; *) echo "FreeBSD test amd64" ;; esac');
  fakeTool('pkg', `
printf '%s|INSTALL_AS_USER=%s\\n' "$*" "\${INSTALL_AS_USER:-unset}" >> "$AMEOS_PKG_LOG"
# Parse -o options and find subcommand
out_dir=
subcmd=
while [ "$#" -gt 0 ]; do
  case "$1" in
  -o)
    case "$2" in
    REPOS_DIR=*)
      rdir=\${2#REPOS_DIR=}
      if [ ! -f "$rdir/AmeOS-stage.conf" ]; then
        echo "missing isolated repo conf in $rdir" >&2
        exit 9
      fi
      ;;
    esac
    shift 2
    ;;
  update|fetch|rquery|repo)
    subcmd=$1
    shift
    break
    ;;
  *) shift ;;
  esac
done
case "$subcmd" in
update) exit 0 ;;
fetch)
  while [ "$#" -gt 0 ]; do
    case "$1" in
    -o) out_dir=$2; shift 2 ;;
    -*) shift ;;
    *)
      mkdir -p "$out_dir/All"
      if [ "$1" = pkg ]; then
        printf 'fake-pkg-bootstrap\\n' > "$out_dir/All/pkg-2.0.0.pkg"
      else
        printf 'fake-archive-%s\\n' "$1" > "$out_dir/All/$1-1.0.pkg"
      fi
      shift
      ;;
    esac
  done
  ;;
rquery)
  echo "pkg-2.0.0"
  ;;
repo)
  mkdir -p "$1"
  printf 'fake-catalog\\n' > "$1/packagesite.pkg"
  printf 'version = 2;\\n' > "$1/meta.conf"
  ;;
esac
`);

  const stagedDir = path.join(temp, 'staged-packages');
  const pkgLog = path.join(temp, 'stage-pkg.log');
  check('stage-desktop-packages.sh stages offline repo, Latest/pkg.pkg, and manifest', () => {
    const r = run([stageExecScript, '--profile', 'desktop-amd64', '--destdir', posix(stagedDir)], {
      env: { AMEOS_TEST_BIN: posix(bin), AMEOS_PKG_LOG: posix(pkgLog) },
    });
    assert.equal(r.status, 0, `${r.stdout}\n${r.stderr}`);
    const abiDir = path.join(stagedDir, testAbi);
    assert.equal(fs.existsSync(path.join(abiDir, 'All/pkg-2.0.0.pkg')), true);
    assert.equal(fs.existsSync(path.join(abiDir, 'All/wayfire-1.0.pkg')), true);
    assert.equal(fs.existsSync(path.join(abiDir, 'All/seatd-1.0.pkg')), true);
    assert.equal(fs.existsSync(path.join(abiDir, 'Latest/pkg.pkg')), true);
    assert.equal(fs.existsSync(path.join(abiDir, 'packagesite.pkg')), true);
    assert.equal(fs.existsSync(path.join(stagedDir, 'repos/AmeOS-offline.conf')), true);
    assert.equal(fs.existsSync(path.join(stagedDir, 'desktop-amd64.pkglist')), true);
    const manifestTxt = fs.readFileSync(path.join(stagedDir, 'PACKAGES-MANIFEST.txt'), 'utf8');
    assert.match(manifestTxt, /profile=desktop-amd64/);
    assert.ok(manifestTxt.includes(`pkg_abi=${testAbi}`));
    assert.match(manifestTxt, /pkg_bootstrap=pkg-2\.0\.0\.pkg/);
    assert.match(manifestTxt, /wayfire-1\.0\.pkg/);
    const log = fs.readFileSync(pkgLog, 'utf8');
    assert.match(log, /INSTALL_AS_USER=yes/);
    assert.match(log, /fetch -y -d -o/);
  });

  // ── Simulated bsdinstall post-configure (offline staged repo + overlay) ────
  const fakeChroot = path.join(bin, 'fake-chroot');
  const chrootLog = path.join(temp, 'chroot.log');
  const targetPkgLog = path.join(temp, 'target-pkg-static.log');
  fs.writeFileSync(fakeChroot, `#!/bin/sh
set -eu
target=$1
shift
printf '%s|%s\\n' "$target" "$*" >> "$AMEOS_CHROOT_LOG"
# Verify the bootstrap archive inside target/tmp is literally named pkg.pkg
# (required by FreeBSD /usr/sbin/pkg's pkg_is_pkg_pkg() check)
rel_pkg=
for arg do
  case "$arg" in /tmp/*/pkg.pkg) rel_pkg=$arg ;; esac
done
[ -n "$rel_pkg" ] || { echo "expected /tmp/.../pkg.pkg argument, got: $*" >&2; exit 21; }
[ -f "$target$rel_pkg" ] || { echo "bootstrap pkg archive missing at $target$rel_pkg" >&2; exit 22; }
# Install a fake target pkg-static into $target/usr/local/sbin/pkg-static
mkdir -p "$target/usr/local/sbin"
cat > "$target/usr/local/sbin/pkg-static" <<'EOS'
#!/bin/sh
set -eu
printf '%s\\n' "$*" >> "$AMEOS_TARGET_PKG_LOG"
rootdir=
repos_dir=
is_install=no
while [ "$#" -gt 0 ]; do
  case "$1" in
  --rootdir) rootdir=$2; shift 2 ;;
  -o)
    case "$2" in REPOS_DIR=*) repos_dir=\${2#REPOS_DIR=} ;; esac
    shift 2
    ;;
  install) is_install=yes; shift ;;
  *) shift ;;
  esac
done
[ -n "$repos_dir" ] && [ -f "$repos_dir/AmeOS-offline.conf" ] || { echo "missing offline repo conf" >&2; exit 31; }
if [ "$is_install" = yes ]; then
  mkdir -p "$rootdir/usr/local/etc/rc.d"
  printf '#!/bin/sh\\n' > "$rootdir/usr/local/etc/rc.d/seatd"
  chmod 755 "$rootdir/usr/local/etc/rc.d/seatd"
fi
EOS
chmod 755 "$target/usr/local/sbin/pkg-static"
`, { mode: 0o755 });

  // Build a real overlay tarball for the simulated media directory.
  const overlaySrc = path.join(temp, 'overlay-src');
  fs.mkdirSync(path.join(overlaySrc, 'etc/pkg'), { recursive: true });
  fs.writeFileSync(path.join(overlaySrc, 'etc/os-release'), 'NAME="AmeOS"\nVARIANT="Desktop"\n');
  fs.writeFileSync(path.join(overlaySrc, 'etc/pkg/AmeOS.conf'), 'AmeOS: { enabled: yes }\n');
  const mediaDir = path.join(temp, 'media-ameos');
  fs.mkdirSync(mediaDir);
  const tarRes = run(['-c', `tar -cf "${posix(path.join(mediaDir, 'overlay.tar'))}" -C "${posix(overlaySrc)}" .`]);
  assert.equal(tarRes.status, 0, tarRes.stderr);
  fs.copyFileSync(path.join(source, 'scripts/install-desktop-packages.sh'), path.join(mediaDir, 'install-desktop-packages.sh'));
  fs.copyFileSync(path.join(source, 'packages/desktop-amd64.pkglist'), path.join(mediaDir, 'desktop-amd64.pkglist'));
  fs.writeFileSync(path.join(mediaDir, 'profile.env'),
    `AMEOS_PROFILE=desktop-amd64\nAMEOS_VERSION=0.3-dev\nPKG_ABI=${testAbi}\nPKG_REPO_BRANCH=latest\nSTAGED_PACKAGES=yes\n`);
  fs.cpSync(stagedDir, path.join(mediaDir, 'packages'), { recursive: true });

  check('bsdinstall-post-configure.sh applies overlay, bootstraps pkg offline, installs packages, and enables seatd', () => {
    const targetRoot = path.join(temp, 'target-mnt');
    fs.mkdirSync(path.join(targetRoot, 'etc'), { recursive: true });
    fs.writeFileSync(path.join(targetRoot, 'etc/rc.conf'), '# user rc.conf\n');

    const r = run([postScript, posix(targetRoot)], {
      env: {
        AMEOS_TEST_BIN: posix(bin),
        AMEOS_MEDIA_DIR: posix(mediaDir),
        AMEOS_CHROOT: posix(fakeChroot),
        AMEOS_CHROOT_LOG: posix(chrootLog),
        AMEOS_TARGET_PKG_LOG: posix(targetPkgLog),
      },
    });
    assert.equal(r.status, 0, `${r.stdout}\n${r.stderr}`);
    assert.match(fs.readFileSync(path.join(targetRoot, 'etc/os-release'), 'utf8'), /VARIANT="Desktop"/);
    assert.equal(fs.existsSync(path.join(targetRoot, 'etc/pkg/AmeOS.conf')), true);
    assert.equal(fs.existsSync(path.join(targetRoot, 'usr/local/share/ameos/desktop-amd64.pkglist')), true);
    assert.equal(fs.existsSync(path.join(targetRoot, 'usr/local/share/ameos/install-desktop-packages.sh')), true);
    // seatd enabled via rc.conf.d without altering user rc.conf
    assert.equal(fs.readFileSync(path.join(targetRoot, 'etc/rc.conf.d/seatd'), 'utf8'), 'seatd_enable="YES"\n');
    assert.equal(fs.readFileSync(path.join(targetRoot, 'etc/rc.conf'), 'utf8'), '# user rc.conf\n');
    // Temporary bootstrap pkg directory inside target/tmp must be cleaned up
    const tmpLeftovers = fs.existsSync(path.join(targetRoot, 'tmp'))
      ? fs.readdirSync(path.join(targetRoot, 'tmp'))
      : [];
    assert.deepEqual(tmpLeftovers, []);
    // Verify pkg-static ran update -f and install --yes --no-repo-update with --rootdir
    const targetCalls = fs.readFileSync(targetPkgLog, 'utf8');
    assert.match(targetCalls, /--rootdir .* update -f/);
    assert.match(targetCalls, /--rootdir .* install --yes --no-repo-update .*wayfire.*seatd/);
  });

  check('bsdinstall-post-configure.sh succeeds cleanly when STAGED_PACKAGES=no', () => {
    const mediaNoStage = path.join(temp, 'media-nostage');
    fs.mkdirSync(mediaNoStage);
    fs.copyFileSync(path.join(mediaDir, 'overlay.tar'), path.join(mediaNoStage, 'overlay.tar'));
    fs.copyFileSync(path.join(source, 'scripts/install-desktop-packages.sh'), path.join(mediaNoStage, 'install-desktop-packages.sh'));
    fs.copyFileSync(path.join(source, 'packages/desktop-amd64.pkglist'), path.join(mediaNoStage, 'desktop-amd64.pkglist'));
    fs.writeFileSync(path.join(mediaNoStage, 'profile.env'),
      `AMEOS_PROFILE=desktop-amd64\nAMEOS_VERSION=0.3-dev\nPKG_ABI=${testAbi}\nPKG_REPO_BRANCH=latest\nSTAGED_PACKAGES=no\n`);
    const targetRoot = path.join(temp, 'target-nostage');
    fs.mkdirSync(targetRoot);

    const r = run([postScript, posix(targetRoot)], {
      env: { AMEOS_MEDIA_DIR: posix(mediaNoStage) },
    });
    assert.equal(r.status, 0, `${r.stdout}\n${r.stderr}`);
    assert.match(r.stdout, /no offline package repo staged/);
    assert.equal(fs.existsSync(path.join(targetRoot, 'etc/os-release')), true);
    assert.equal(fs.existsSync(path.join(targetRoot, 'usr/local/share/ameos/install-desktop-packages.sh')), true);
  });

  console.log(`\n${passed} desktop package checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-desktop-pkg-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
