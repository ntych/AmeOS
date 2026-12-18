// SPDX-License-Identifier: BSD-2-Clause
// Tests for desktop package staging (including FreeBSD All/Hashed/ layout),
// offline/rootdir installation, bsdinstall post-configure hook, and
// build-desktop.sh. Runs on any POSIX host (or Windows with Git Bash) with
// fake pkg/chroot/dialog tools; no FreeBSD required.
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
  const checkPkgScript = posix(path.join(source, 'scripts/check-desktop-packages.sh'));

  // ── POSIX shell syntax checks ──────────────────────────────────────────────
  check('all desktop integration scripts pass POSIX sh -n syntax check', () => {
    for (const s of [stageScript, installScript, postScript, buildDesktopScript, checkPkgScript]) {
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

  check('build-desktop.sh --plan supports --offline and rejects invalid destdir', () => {
    const r = run([buildDesktopScript, '--plan', '--offline']);
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /cargo build --release --locked --offline.*-p amede/);
    assert.match(r.stdout, /\/usr\/local\/bin\/amede/);

    const bad = run([buildDesktopScript, '--plan', '--destdir', 'relative/path']);
    assert.notEqual(bad.status, 0);
    assert.match(bad.stderr, /absolute path/);
  });

  check('install and staging validators reject malformed and option-like manifest entries', () => {
    for (const badLine of ['bad;pkg', '-n', '--dry-run']) {
      const badManifest = path.join(temp, `bad-${passed}-${Math.random().toString(16).slice(2, 6)}.pkglist`);
      fs.writeFileSync(badManifest, `wayfire\n${badLine}\n`);
      const r = run([installScript, '--dry-run', '--manifest', posix(badManifest)]);
      assert.notEqual(r.status, 0, `expected failure for ${badLine}`);
      assert.match(r.stderr, /invalid package name/);
    }
    // Also verify stage-desktop-packages.sh rejects option-like manifest entries
    const badRepo = path.join(temp, 'bad-manifest-repo');
    fs.mkdirSync(path.join(badRepo, 'ameos/scripts'), { recursive: true });
    fs.mkdirSync(path.join(badRepo, 'ameos/profiles'), { recursive: true });
    fs.mkdirSync(path.join(badRepo, 'ameos/packages'), { recursive: true });
    fs.copyFileSync(path.join(source, 'scripts/stage-desktop-packages.sh'),
      path.join(badRepo, 'ameos/scripts/stage-desktop-packages.sh'));
    fs.copyFileSync(path.join(source, 'profiles/desktop-amd64.conf'),
      path.join(badRepo, 'ameos/profiles/desktop-amd64.conf'));
    fs.writeFileSync(path.join(badRepo, 'ameos/packages/desktop-amd64.pkglist'), '-n\nwayfire\n');
    const rStage = run([posix(path.join(badRepo, 'ameos/scripts/stage-desktop-packages.sh')), '--plan']);
    assert.notEqual(rStage.status, 0);
    assert.match(rStage.stderr, /invalid package name/);
  });

  // ── Simulated native FreeBSD staging with hashed pkg paths ─────────────────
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
  // Simulate official FreeBSD 16 hashed repository paths (All/Hashed/<name>-<ver>~<hash>.pkg)
  // without creating flat All/<name>-<ver>.pkg symlinks.
  fakeTool('pkg', `
if [ "\${1:-}" = -N ]; then
  if [ "\${AMEOS_PKG_UNBOOTSTRAPPED:-no}" = yes ]; then
    exit 1
  fi
  exit 0
fi
printf '%s|INSTALL_AS_USER=%s\\n' "$*" "\${INSTALL_AS_USER:-unset}" >> "\${AMEOS_PKG_LOG:-/dev/null}"
if [ "\${1:-}" = config ]; then
  echo "unexpected online pkg config call" >&2
  exit 99
fi
out_dir=
subcmd=
repos_dir=
while [ "$#" -gt 0 ]; do
  case "$1" in
  -o)
    case "$2" in REPOS_DIR=*) repos_dir=\${2#REPOS_DIR=} ;; esac
    shift 2
    ;;
  update|fetch|rquery|repo|install)
    subcmd=$1
    shift
    break
    ;;
  *) shift ;;
  esac
done
case "$subcmd" in
update)
  [ -n "$repos_dir" ] || exit 9
  exit 0
  ;;
fetch)
  after_dd=no
  while [ "$#" -gt 0 ]; do
    if [ "$after_dd" = no ]; then
      case "$1" in
      --) after_dd=yes; shift; continue ;;
      -o) out_dir=$2; shift 2; continue ;;
      -*) shift; continue ;;
      esac
    fi
    mkdir -p "$out_dir/All/Hashed"
    if [ "$1" = pkg ]; then
      printf 'fake-pkg-bootstrap\\n' > "$out_dir/All/Hashed/pkg-2.9.4~2\\$xgeu1xbn.pkg"
    else
      printf 'fake-archive-%s\\n' "$1" > "$out_dir/All/Hashed/$1-1.0~abcd1234.pkg"
    fi
    shift
  done
  ;;
rquery)
  echo "pkg-2.9.4"
  ;;
repo)
  mkdir -p "$1"
  printf 'fake-catalog\\n' > "$1/packagesite.pkg"
  printf 'version = 2;\\n' > "$1/meta.conf"
  ;;
install)
  # Offline --verify dry-run check
  exit 0
  ;;
esac
`);

  check('stage-desktop-packages.sh fails cleanly if host pkg is not bootstrapped (pkg -N)', () => {
    const dest = path.join(temp, 'unbootstrapped-dest');
    const unbootLog = path.join(temp, 'unboot-pkg.log');
    const r = run([stageExecScript, '--profile', 'desktop-amd64', '--destdir', posix(dest)], {
      env: {
        AMEOS_TEST_BIN: posix(bin),
        AMEOS_PKG_UNBOOTSTRAPPED: 'yes',
        AMEOS_PKG_LOG: posix(unbootLog),
      },
    });
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /not bootstrapped/);
    assert.equal(fs.existsSync(unbootLog), false);
  });

  const stagedDir = path.join(temp, 'staged-packages');
  const pkgLog = path.join(temp, 'stage-pkg.log');
  check('stage-desktop-packages.sh supports All/Hashed/ paths, creates Latest/pkg.pkg, and passes --verify', () => {
    const r = run([stageExecScript, '--profile', 'desktop-amd64', '--destdir', posix(stagedDir)], {
      env: { AMEOS_TEST_BIN: posix(bin), AMEOS_PKG_LOG: posix(pkgLog) },
    });
    assert.equal(r.status, 0, `${r.stdout}\n${r.stderr}`);
    const abiDir = path.join(stagedDir, testAbi);
    assert.equal(fs.existsSync(path.join(abiDir, 'All/Hashed/pkg-2.9.4~2$xgeu1xbn.pkg')), true);
    assert.equal(fs.existsSync(path.join(abiDir, 'All/Hashed/wayfire-1.0~abcd1234.pkg')), true);
    assert.equal(fs.existsSync(path.join(abiDir, 'All/Hashed/seatd-1.0~abcd1234.pkg')), true);
    assert.equal(fs.existsSync(path.join(abiDir, 'Latest/pkg.pkg')), true);
    assert.equal(fs.existsSync(path.join(abiDir, 'packagesite.pkg')), true);
    const manifestTxt = fs.readFileSync(path.join(stagedDir, 'PACKAGES-MANIFEST.txt'), 'utf8');
    assert.match(manifestTxt, /profile=desktop-amd64/);
    assert.ok(manifestTxt.includes(`pkg_abi=${testAbi}`));
    assert.match(manifestTxt, /pkg_bootstrap=Hashed\/pkg-2\.9\.4~2\$xgeu1xbn\.pkg/);
    assert.match(manifestTxt, /Hashed\/wayfire-1\.0~abcd1234\.pkg/);
    const log = fs.readFileSync(pkgLog, 'utf8');
    assert.match(log, /INSTALL_AS_USER=yes/);
    assert.match(log, /fetch -y -d -s -o .* -- pkg /);

    // Offline --verify succeeds on valid repo
    const vr = run([stageExecScript, '--verify', '--profile', 'desktop-amd64', '--destdir', posix(stagedDir)], {
      env: { AMEOS_TEST_BIN: posix(bin), AMEOS_PKG_LOG: posix(pkgLog) },
    });
    assert.equal(vr.status, 0, `${vr.stdout}\n${vr.stderr}`);

    // Offline --verify rejects incomplete repo (missing catalog or missing package)
    const brokenRepo = path.join(temp, 'broken-staged');
    fs.cpSync(stagedDir, brokenRepo, { recursive: true });
    fs.unlinkSync(path.join(brokenRepo, testAbi, 'All/Hashed/seatd-1.0~abcd1234.pkg'));
    const badVr = run([stageExecScript, '--verify', '--profile', 'desktop-amd64', '--destdir', posix(brokenRepo)], {
      env: { AMEOS_TEST_BIN: posix(bin) },
    });
    assert.notEqual(badVr.status, 0);
    assert.match(badVr.stderr, /missing package archive for: seatd/);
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
rel_pkg=
for arg do
  case "$arg" in /tmp/*/pkg.pkg) rel_pkg=$arg ;; esac
done
[ -n "$rel_pkg" ] || { echo "expected /tmp/.../pkg.pkg argument, got: $*" >&2; exit 21; }
[ -f "$target$rel_pkg" ] || { echo "bootstrap pkg archive missing at $target$rel_pkg" >&2; exit 22; }
mkdir -p "$target/usr/local/sbin"
cat > "$target/usr/local/sbin/pkg-static" <<'EOS'
#!/bin/sh
set -eu
printf '%s\\n' "$*" >> "$AMEOS_TARGET_PKG_LOG"
if [ "\${AMEOS_FAIL_INSTALL:-no}" = yes ]; then
  echo "simulated offline pkg install failure" >&2
  exit 42
fi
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

  // Build an overlay tarball containing etc/rc.conf.local with conflicting defaults.
  const overlaySrc = path.join(temp, 'overlay-src');
  fs.mkdirSync(path.join(overlaySrc, 'etc/pkg'), { recursive: true });
  fs.writeFileSync(path.join(overlaySrc, 'etc/os-release'), 'NAME="AmeOS"\nVARIANT="Desktop"\n');
  fs.writeFileSync(path.join(overlaySrc, 'etc/pkg/AmeOS.conf'), 'AmeOS: { enabled: yes }\n');
  fs.writeFileSync(path.join(overlaySrc, 'etc/rc.conf.local'),
    ': "${hostname:=ameos}"\nosrelease_enable="NO"\nntpd_enable="YES"\nntpd_flags="-g"\nzfs_enable="YES"\nsyslogd_flags="-ss"\nvfs_usermount="YES"\n');
  const mediaDir = path.join(temp, 'media-ameos');
  fs.mkdirSync(mediaDir);
  const tarRes = run(['-c', `tar -cf "${posix(path.join(mediaDir, 'overlay.tar'))}" -C "${posix(overlaySrc)}" .`]);
  assert.equal(tarRes.status, 0, tarRes.stderr);
  fs.copyFileSync(path.join(source, 'scripts/install-desktop-packages.sh'), path.join(mediaDir, 'install-desktop-packages.sh'));
  fs.copyFileSync(path.join(source, 'packages/desktop-amd64.pkglist'), path.join(mediaDir, 'desktop-amd64.pkglist'));
  fs.writeFileSync(path.join(mediaDir, 'profile.env'),
    `AMEOS_PROFILE=desktop-amd64\nAMEOS_VERSION=0.3-dev\nPKG_ABI=${testAbi}\nPKG_REPO_BRANCH=latest\nSTAGED_PACKAGES=yes\n`);
  fs.cpSync(stagedDir, path.join(mediaDir, 'packages'), { recursive: true });

  check('install-desktop-packages.sh detects ABI offline without invoking unbootstrapped pkg config', () => {
    const standalone = path.join(temp, 'standalone-install');
    fs.mkdirSync(standalone);
    fs.copyFileSync(path.join(source, 'scripts/install-desktop-packages.sh'), path.join(standalone, 'install-desktop-packages.sh'));
    fs.copyFileSync(path.join(source, 'packages/desktop-amd64.pkglist'), path.join(standalone, 'desktop-amd64.pkglist'));
    const targetOffline = path.join(temp, 'target-auto-abi');
    fs.mkdirSync(targetOffline);
    const r = run([
      posix(path.join(standalone, 'install-desktop-packages.sh')),
      '--apply',
      '--repo-dir', posix(stagedDir),
      '--rootdir', posix(targetOffline),
    ], {
      env: {
        AMEOS_TEST_BIN: posix(bin),
        AMEOS_PKG_UNBOOTSTRAPPED: 'yes',
        AMEOS_CHROOT: posix(fakeChroot),
        AMEOS_CHROOT_LOG: posix(chrootLog),
        AMEOS_TARGET_PKG_LOG: posix(targetPkgLog),
      },
    });
    assert.equal(r.status, 0, `${r.stdout}\n${r.stderr}`);
  });

  check('bsdinstall-post-configure.sh preserves bsdinstall rc.conf choices, installs packages, and enables seatd', () => {
    const targetRoot = path.join(temp, 'target-mnt');
    fs.mkdirSync(path.join(targetRoot, 'etc'), { recursive: true });
    fs.writeFileSync(path.join(targetRoot, 'etc/rc.conf'),
      'hostname="sakura-workstation"\nsyslogd_flags="-c"\n');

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
    // rc.conf.local must preserve bsdinstall hostname/ntpd/zfs/syslogd_flags while keeping AmeOS defaults
    const rcLocal = fs.readFileSync(path.join(targetRoot, 'etc/rc.conf.local'), 'utf8');
    assert.doesNotMatch(rcLocal, /hostname/);
    assert.doesNotMatch(rcLocal, /ntpd_enable/);
    assert.doesNotMatch(rcLocal, /zfs_enable/);
    assert.doesNotMatch(rcLocal, /syslogd_flags/);
    assert.match(rcLocal, /osrelease_enable="NO"/);
    assert.match(rcLocal, /vfs_usermount="YES"/);
    assert.equal(fs.existsSync(path.join(targetRoot, '.rc.conf.local.saved')), false);
    // seatd enabled via rc.conf.d without altering user rc.conf
    assert.equal(fs.readFileSync(path.join(targetRoot, 'etc/rc.conf.d/seatd'), 'utf8'), 'seatd_enable="YES"\n');
    assert.equal(fs.readFileSync(path.join(targetRoot, 'etc/rc.conf'), 'utf8'),
      'hostname="sakura-workstation"\nsyslogd_flags="-c"\n');
    // Temporary bootstrap pkg directory inside target/tmp must be cleaned up
    const tmpLeftovers = fs.existsSync(path.join(targetRoot, 'tmp'))
      ? fs.readdirSync(path.join(targetRoot, 'tmp'))
      : [];
    assert.deepEqual(tmpLeftovers, []);
    // Persistent log created
    assert.equal(fs.existsSync(path.join(targetRoot, 'var/log/ameos-post-configure.log')), true);
    const targetCalls = fs.readFileSync(targetPkgLog, 'utf8');
    assert.match(targetCalls, /--rootdir .* install --yes --no-repo-update -- .*wayfire.*seatd/);
  });

  check('bsdinstall-post-configure.sh surfaces failures via installer dialog and persistent log', () => {
    const dialogLog = path.join(temp, 'dialog.log');
    const fakeDialog = path.join(bin, 'fake-bsddialog');
    fs.writeFileSync(fakeDialog, '#!/bin/sh\nprintf "%s\\n" "$*" >> "$AMEOS_DIALOG_LOG"\n', { mode: 0o755 });
    const targetFail = path.join(temp, 'target-fail');
    fs.mkdirSync(path.join(targetFail, 'etc'), { recursive: true });

    const r = run([postScript, posix(targetFail)], {
      env: {
        AMEOS_TEST_BIN: posix(bin),
        AMEOS_MEDIA_DIR: posix(mediaDir),
        AMEOS_CHROOT: posix(fakeChroot),
        AMEOS_CHROOT_LOG: posix(chrootLog),
        AMEOS_TARGET_PKG_LOG: posix(targetPkgLog),
        AMEOS_FAIL_INSTALL: 'yes',
        AMEOS_DIALOG: posix(fakeDialog),
        AMEOS_DIALOG_LOG: posix(dialogLog),
      },
    });
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /AMEOS POST-CONFIGURE ERROR/);
    const logContent = fs.readFileSync(path.join(targetFail, 'var/log/ameos-post-configure.log'), 'utf8');
    assert.match(logContent, /simulated offline pkg install failure/);
    assert.match(logContent, /AMEOS POST-CONFIGURE ERROR/);
    const dlg = fs.readFileSync(dialogLog, 'utf8');
    assert.match(dlg, /--title Desktop Setup Failed --msgbox/);
    assert.match(dlg, /\/var\/log\/ameos-post-configure\.log/);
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
