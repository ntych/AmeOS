// SPDX-License-Identifier: BSD-2-Clause
// Exercise orchestration with a tiny Git repository and fake build tools.
// These tests do not compile FreeBSD or prove that an image boots.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const parent = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(parent, 'ameos-release-test-'));
const repo = path.join(temp, 'repo');
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = value => process.platform === 'win32'
  ? value.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, drive) => `/${drive.toLowerCase()}`)
  : value;
let passed = 0;

function run(command, args, options = {}) {
  const env = { ...process.env, ...options.env };
  if (process.platform === 'win32' && command === shell) {
    env.PATH = `/mingw64/bin:/usr/bin:/bin:${env.PATH}`;
  }
  const result = spawnSync(command, args, {
    cwd: repo, encoding: 'utf8', timeout: 30000, ...options, env,
  });
  if (result.error) throw result.error;
  assert.equal(result.signal, null, `process interrupted: ${result.stderr}`);
  return result;
}

function git(...args) {
  const result = run('git', [
    '-c', 'core.autocrlf=false', '-c', 'core.hooksPath=/dev/null',
    '-c', 'commit.gpgsign=false', '-c', 'user.name=AmeOS Tests',
    '-c', 'user.email=tests@example.invalid', ...args,
  ]);
  assert.equal(result.status, 0, result.stderr);
  return result.stdout.trim();
}

function write(relative, content) {
  const target = path.join(repo, relative);
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, content);
}

function check(name, callback) {
  callback();
  passed += 1;
  console.log(`ok ${passed} - ${name}`);
}

let sequence = 0;
function invoke(args = [], env = {}, work = path.join(temp, `build-${++sequence}`)) {
  const existed = fs.existsSync(work);
  const command = [posix(path.join(repo, 'ameos/scripts/build-release.sh')),
    '--workdir', posix(work), ...args];
  // Set PATH inside MSYS too: its startup can prepend the bundled tools.
  const shellArgs = env.AMEOS_TEST_BIN
    ? ['-c', 'PATH="$AMEOS_TEST_BIN:$PATH"; export PATH; . "$0"', ...command]
    : command;
  return {
    ...run(shell, shellArgs, { env }),
    work,
    existed,
  };
}

function reject(result, pattern) {
  assert.notEqual(result.status, 0, result.stdout);
  assert.match(result.stderr, pattern);
  assert.equal(fs.existsSync(result.work), result.existed, 'rejected command changed path existence');
}

try {
  fs.mkdirSync(repo);
  git('init', '-q');
  write('Makefile', '# Test-only source tree; never compile this fixture.\n');
  write('sys/conf/newvers.sh', 'TYPE="FreeBSD"\nREVISION="16.0"\nBRANCH="CURRENT"\n');
  git('add', '.');
  git('commit', '-qm', 'fixture base');
  const base = git('rev-parse', 'HEAD');
  for (const relative of ['.gitattributes', 'scripts/build-release.sh', 'scripts/apply-overlay.sh',
    'scripts/stage-desktop-packages.sh', 'scripts/install-desktop-packages.sh',
    'scripts/bsdinstall-post-configure.sh', 'scripts/build-loader.sh',
    'scripts/build-desktop.sh', 'scripts/sign-release.sh',
    'profiles/base-amd64.conf', 'profiles/base-amd64.src.conf',
    'profiles/compact-amd64.conf', 'profiles/compact-amd64.src.conf',
    'profiles/desktop-amd64.conf', 'profiles/desktop-amd64.src.conf',
    'packages/desktop-amd64.pkglist',
    'overlay/README.md', 'overlay/etc/os-release', 'overlay/etc/pkg/AmeOS.conf',
    'overlay/etc/xdg/wayfire/wayfire-amede.ini',
    'overlay/usr/local/bin/amede-session',
    'overlay/usr/local/share/wayland-sessions/amede.desktop']) {
    let content = fs.readFileSync(path.join(source, relative), 'utf8');
    // Windows NTFS forbids ':' in directory names; keep real FreeBSD:16:amd64 on POSIX.
    if (process.platform === 'win32' && relative === 'profiles/desktop-amd64.conf') {
      content = content.replace('FreeBSD:16:amd64', 'FreeBSD-16-amd64');
    }
    write(`ameos/${relative}`, content);
  }
  write('ameos/base-revision', `${base}\n`);
  git('add', '.');
  git('commit', '-qm', 'fixture integration');
  const head = git('rev-parse', 'HEAD');
  const script = posix(path.join(repo, 'ameos/scripts/build-release.sh'));

  check('POSIX shell syntax', () => {
    assert.equal(run(shell, ['-n', script]).status, 0);
  });
  check('plan selects committed HEAD and creates no files', () => {
    const result = invoke(['--plan']);
    assert.equal(result.status, 0, result.stderr);
    assert.ok(result.stdout.includes(`Source snapshot: ${head}`));
    assert.ok(result.stdout.includes(`Pinned FreeBSD base: ${base}`));
    assert.equal(fs.existsSync(result.work), false);
    assert.equal(git('status', '--porcelain'), '');
  });
  check('help does not require a workdir', () => {
    const result = run(shell, [script, '--help']);
    assert.equal(result.status, 0);
    assert.match(result.stdout, /Usage:/);
  });
  check('invalid jobs are rejected', () => {
    for (const jobs of ['0', '-1', '2x', '01', '']) {
      reject(invoke(['--plan', '--jobs', jobs]), /positive integer/);
    }
  });
  check('unsafe and relative paths are rejected', () => {
    for (const work of ['relative', '/', '/tmp/../ameos', '/tmp/ameos space', '/tmp/a;id']) {
      reject(invoke(['--plan'], {}, work), /absolute path|simple path components/);
    }
  });
  check('source directory cannot contain build output', () => {
    reject(invoke(['--plan'], {}, path.join(repo, 'output')), /outside the source checkout/);
  });
  check('existing directories and their contents are preserved', () => {
    const existing = path.join(temp, 'existing');
    fs.mkdirSync(existing);
    fs.writeFileSync(path.join(existing, 'sentinel'), 'keep');
    const result = invoke(['--plan'], {}, existing);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /already exists/);
    assert.equal(fs.readFileSync(path.join(existing, 'sentinel'), 'utf8'), 'keep');
  });
  check('missing option values and unknown options are rejected', () => {
    reject(invoke(['--jobs']), /missing value/);
    reject(invoke(['--unknown']), /unknown argument/);
  });
  check('dirty checkout warns in plan and stops a real build', () => {
    write('uncommitted.txt', 'not part of HEAD\n');
    const plan = invoke(['--plan']);
    assert.equal(plan.status, 0);
    assert.match(plan.stdout, /uncommitted files/);
    reject(invoke(), /checkout is dirty/);
    fs.unlinkSync(path.join(repo, 'uncommitted.txt'));
  });
  check('missing or malformed base revision is rejected', () => {
    write('ameos/base-revision', `${'1'.repeat(40)}\n`);
    reject(invoke(['--plan']), /pinned base is not an ancestor/);
    write('ameos/base-revision', 'not-a-commit\n');
    reject(invoke(['--plan']), /invalid base revision/);
    git('checkout', '--', 'ameos/base-revision');
  });
  check('unsupported target is rejected', () => {
    write('ameos/profiles/base-amd64.conf', 'TARGET=arm64\nTARGET_ARCH=aarch64\nKERNCONF=GENERIC\n');
    reject(invoke(['--plan']), /unsupported target/);
    git('checkout', '--', 'ameos/profiles/base-amd64.conf');
  });
  check('invalid base metadata is rejected before make runs', () => {
    write('sys/conf/newvers.sh', 'TYPE="FreeBSD"\nREVISION="invalid"\nBRANCH="CURRENT"\n');
    reject(invoke(['--plan']), /invalid FreeBSD revision/);
    git('checkout', '--', 'sys/conf/newvers.sh');
  });

  // Simulate the FreeBSD host, leaving Git and archive extraction real.
  const bin = path.join(temp, 'bin');
  fs.mkdirSync(bin);
  function tool(name, content) {
    const target = path.join(bin, name);
    fs.writeFileSync(target, `#!/bin/sh\nset -eu\n${content}\n`, { mode: 0o755 });
  }
  tool('uname', 'case "$1" in -s) echo FreeBSD ;; -m) echo amd64 ;; *) echo "FreeBSD test amd64" ;; esac');
  tool('id', 'echo 1002');
  tool('df', 'printf "Filesystem 1024-blocks Used Available Capacity Mounted\\nfixture 67108864 0 %s 0%% /\\n" "${AMEOS_TEST_FREE_KIB:-67108864}"');
  tool('sysctl', 'echo 3176628224');
  tool('swapinfo', 'echo "Device 1K-blocks Used Avail Capacity"');
  for (const name of ['sha256', 'sha512', 'makefs', 'mkimg', 'etdump']) {
    tool(name, 'echo fixture-checksum');
  }
  tool('make', `
# Support make -V .OBJDIR query cleanly without logging it as a build stage.
prev=
for arg do
  if [ "$prev" = -V ] && [ "$arg" = .OBJDIR ]; then
    printf '%s/release\\n' "$MAKEOBJDIRPREFIX"
    exit 0
  fi
  prev=$arg
done
printf '%s|%s|%s|%s\\n' "$*" "$MAKEOBJDIRPREFIX" "\${MAKEFLAGS-unset}" "$SOURCE_DATE_EPOCH" >> "$AMEOS_TEST_CALLS"
stage=
dest=
release=
for arg do
  case "$arg" in
  buildworld|buildkernel|obj|disc1|release|install) stage=$arg ;;
  DESTDIR=*) dest=\${arg#DESTDIR=} ;;
  OSRELEASE=*) release=\${arg#OSRELEASE=} ;;
  esac
done
if [ "$stage" = "\${AMEOS_TEST_FAIL_STAGE-}" ]; then
  echo "simulated $stage failure" >&2
  exit 17
fi
if [ "$stage" = obj ]; then
  mkdir -p "$MAKEOBJDIRPREFIX/release"
fi
if [ "$stage" = disc1 ]; then
  mkdir -p "$MAKEOBJDIRPREFIX/release/disc1/usr/libexec/bsdinstall"
  printf '#mtree 2.0\\n./usr type=dir uname=root gname=wheel mode=0755\\n' > "$MAKEOBJDIRPREFIX/release/disc1/METALOG"
fi
if [ "$stage" = install ] && [ "\${AMEOS_TEST_NO_MEDIA-}" != yes ]; then
  printf 'fixture ISO\\n' > "$dest/$release-disc1.iso"
  printf 'fixture USB\\n' > "$dest/$release-memstick.img"
fi`);
  tool('mtree', `
if [ "\${1:-}" = -c ]; then
  printf '. type=dir mode=0755\\n./overlay.tar type=file mode=0644 size=128\\n./profile.env type=file mode=0644 size=64\\n'
else
  cat
fi`);
  tool('pkg', `
if [ "\${1:-}" = -N ]; then
  if [ "\${AMEOS_TEST_PKG_UNBOOTSTRAPPED:-no}" = yes ]; then exit 1; fi
  exit 0
fi
printf '%s\\n' "$*" >> "\${AMEOS_TEST_PKG_CALLS:-/dev/null}"
out_dir=
subcmd=
while [ "$#" -gt 0 ]; do
  case "$1" in
  -o) shift 2 ;;
  update|fetch|rquery|repo|install) subcmd=$1; shift; break ;;
  *) shift ;;
  esac
done
case "$subcmd" in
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
      printf 'fake-pkg\\n' > "$out_dir/All/Hashed/pkg-2.9.4~2\\$xgeu1xbn.pkg"
    else
      printf 'fake-%s\\n' "$1" > "$out_dir/All/Hashed/$1-1.0~abcd1234.pkg"
    fi
    shift
  done
  ;;
rquery) echo "pkg-2.9.4" ;;
repo) mkdir -p "$1"; printf 'catalog\\n' > "$1/packagesite.pkg" ;;
install) exit 0 ;;
esac`);
  tool('cargo', `
printf '%s\\n' "$*" >> "\${AMEOS_TEST_CARGO_CALLS:-/dev/null}"
manifest=
pkg=
while [ "$#" -gt 0 ]; do
  case "$1" in
  --manifest-path) manifest=$2; shift 2 ;;
  -p) pkg=$2; shift 2 ;;
  *) shift ;;
  esac
done
target_dir="$(dirname "$manifest")/target/release"
mkdir -p "$target_dir"
printf 'fake-bin-%s\\n' "$pkg" > "$target_dir/$pkg"
chmod 755 "$target_dir/$pkg"`);
  tool('signify', `
msg=; out=
while [ "$#" -gt 0 ]; do
  case "$1" in -m) msg=$2; shift 2 ;; -x) out=$2; shift 2 ;; *) shift ;; esac
done
printf 'untrusted comment: test sig\\nFAKE_SIG\\n' > "$out"
cat "$msg" >> "$out"`);
  const calls = path.join(temp, 'calls.txt');
  const env = {
    AMEOS_TEST_BIN: posix(bin),
    AMEOS_TEST_CALLS: posix(calls),
  };
  check('native check works as an ordinary user without creating output', () => {
    const result = invoke(['--check'], env);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /Host resources:/);
    assert.equal(fs.existsSync(result.work), false);
    assert.equal(fs.existsSync(calls), false);
  });
  check('disk reserve prevents starting a build', () => {
    reject(invoke([], { ...env, AMEOS_TEST_FREE_KIB: '1024' }), /less than 2048 MiB/);
    assert.equal(fs.existsSync(calls), false);
  });
  check('unknown profiles and conflicting modes are rejected', () => {
    reject(invoke(['--plan', '--profile', '../bad']), /unknown build profile/);
    reject(invoke(['--plan', '--check']), /mutually exclusive/);
  });
  check('compact profile selects its own source options and filename prefix', () => {
    const result = invoke(['--plan', '--profile', 'compact-amd64']);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /AmeOS-0.1-dev-compact-amd64/);
  });
  check('a failed world build stops all later stages', () => {
    const result = invoke([], { ...env, AMEOS_TEST_FAIL_STAGE: 'buildworld' });
    assert.equal(result.status, 17, `${result.stdout}\n${result.stderr}`);
    assert.match(fs.readFileSync(path.join(result.work, 'buildworld.log'), 'utf8'), /simulated buildworld failure/);
    assert.equal(fs.existsSync(path.join(result.work, 'buildkernel.log')), false);
    assert.equal(fs.readFileSync(calls, 'utf8').trim().split('\n').length, 1);
  });
  check('successful orchestration isolates output and records provenance', () => {
    fs.writeFileSync(calls, '');
    const result = invoke([], { ...env, MAKEFLAGS: 'host-override' });
    const pkgLogFile = path.join(result.work, 'packages.log');
    const pkgLogText = fs.existsSync(pkgLogFile) ? fs.readFileSync(pkgLogFile, 'utf8') : '';
    assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}\n--- packages.log ---\n${pkgLogText}`);
    assert.match(result.stdout, /boot testing is still required/);
    const records = fs.readFileSync(calls, 'utf8').trim().split('\n');
    assert.equal(records.length, 4);
    for (const record of records) {
      assert.ok(record.includes(`${posix(result.work)}/obj`));
      assert.match(record, /\|unset\|[0-9]+$/);
    }
    for (const record of records.slice(2)) {
      for (const flag of ['NOPORTS=yes', 'NOPKG=yes', 'NOPKGBASE=yes']) {
        assert.ok(record.includes(flag));
      }
      assert.ok(record.includes('REVISION=16.0 BRANCH=CURRENT'));
    }
    assert.ok(records[3].includes(`DESTDIR=${posix(result.work)}/artifacts`));
    const info = fs.readFileSync(path.join(result.work, 'artifacts/BUILD-INFO.txt'), 'utf8');
    assert.ok(info.includes(`source_commit=${head}`));
    assert.ok(info.includes(`freebsd_base=${base}`));
    assert.ok(fs.existsSync(path.join(result.work, 'overlay.log')));
    assert.ok(fs.existsSync(path.join(result.work, 'artifacts/AmeOS-0.1-dev-amd64-overlay.tar')));
    const stagedOsRelease = fs.readFileSync(path.join(result.work, 'overlay/etc/os-release'), 'utf8');
    assert.ok(stagedOsRelease.includes(`BUILD_ID="${head}"`));
    assert.ok(stagedOsRelease.includes('VARIANT="Console"'));
    assert.ok(fs.existsSync(path.join(result.work, 'artifacts/CHECKSUM.SHA256')));
    assert.equal(git('status', '--porcelain'), '');
  });
  check('missing media is a failure even when make succeeds', () => {
    const result = invoke([], { ...env, AMEOS_TEST_NO_MEDIA: 'yes' });
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /missing disc1 ISO/);
  });

  // ── Desktop profile package integration tests ──────────────────────────────
  const desktopAbi = process.platform === 'win32' ? 'FreeBSD-16-amd64' : 'FreeBSD:16:amd64';
  check('desktop plan reports package staging and rejects invalid flag combinations', () => {
    const plan = invoke(['--plan', '--profile', 'desktop-amd64']);
    assert.equal(plan.status, 0, plan.stderr);
    assert.match(plan.stdout, /Package manifest: ameos\/packages\/desktop-amd64\.pkglist/);
    assert.match(plan.stdout, /stage via stage-desktop-packages\.sh/);
    assert.match(plan.stdout, /local\.post-configure/);

    const noStagePlan = invoke(['--plan', '--profile', 'desktop-amd64', '--no-stage-packages', '--with-rust-bins']);
    assert.equal(noStagePlan.status, 0, noStagePlan.stderr);
    assert.match(noStagePlan.stdout, /disabled \(--no-stage-packages/);
    assert.match(noStagePlan.stdout, /Rust binaries: enabled/);

    reject(invoke(['--plan', '--profile', 'base-amd64', '--no-stage-packages']), /only valid for desktop/);
    reject(invoke(['--plan', '--profile', 'desktop-amd64', '--no-stage-packages', '--packages-dir', '/tmp']), /mutually exclusive/);
  });

  check('desktop build stages packages, embeds overlay and local.post-configure into disc1, and keeps NOPKGBASE=yes', () => {
    fs.writeFileSync(calls, '');
    const pkgCalls = path.join(temp, 'desktop-pkg-calls.txt');
    const result = invoke(['--profile', 'desktop-amd64'], {
      ...env,
      AMEOS_TEST_PKG_CALLS: posix(pkgCalls),
    });
    const pkgLogFile = path.join(result.work, 'packages.log');
    const pkgLogText = fs.existsSync(pkgLogFile) ? fs.readFileSync(pkgLogFile, 'utf8') : '';
    assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}\n--- packages.log ---\n${pkgLogText}`);
    const records = fs.readFileSync(calls, 'utf8').trim().split('\n');
    // buildworld, buildkernel, obj, disc1, release, install
    assert.equal(records.length, 6);
    for (const record of records.slice(2)) {
      assert.ok(record.includes('NOPKG=yes'), `expected NOPKG=yes in: ${record}`);
      assert.ok(record.includes('NOPKGBASE=yes'), `expected NOPKGBASE=yes in: ${record}`);
    }
    const disc1 = path.join(result.work, 'obj/release/disc1');
    assert.equal(fs.existsSync(path.join(disc1, 'usr/ameos/overlay.tar')), true);
    assert.equal(fs.existsSync(path.join(disc1, 'usr/ameos/install-desktop-packages.sh')), true);
    assert.equal(fs.existsSync(path.join(disc1, 'usr/ameos/desktop-amd64.pkglist')), true);
    assert.equal(fs.existsSync(path.join(disc1, `usr/ameos/packages/${desktopAbi}/Latest/pkg.pkg`)), true);
    assert.equal(fs.existsSync(path.join(disc1, 'usr/libexec/bsdinstall/local.post-configure')), true);
    const metalog = fs.readFileSync(path.join(disc1, 'METALOG'), 'utf8');
    assert.match(metalog, /^\.\/usr\/ameos type=dir .* uname=root gname=wheel$/m);
    assert.match(metalog, /^\.\/usr\/libexec\/bsdinstall\/local\.post-configure type=file uname=root gname=wheel mode=0755$/m);
    const profileEnv = fs.readFileSync(path.join(disc1, 'usr/ameos/profile.env'), 'utf8');
    assert.match(profileEnv, /STAGED_PACKAGES=yes/);
    assert.equal(fs.existsSync(path.join(result.work, 'artifacts/PACKAGES-MANIFEST.txt')), true);
    const info = fs.readFileSync(path.join(result.work, 'artifacts/BUILD-INFO.txt'), 'utf8');
    assert.match(info, /with_packages=yes/);
    assert.match(info, /staged_packages=yes/);
    assert.equal(fs.existsSync(pkgCalls), true);
  });

  check('desktop build with --no-stage-packages and --with-rust-bins stays offline (cargo --offline) and validates --packages-dir', () => {
    fs.writeFileSync(calls, '');
    const pkgCalls = path.join(temp, 'nostage-pkg-calls.txt');
    const cargoCalls = path.join(temp, 'nostage-cargo-calls.txt');
    // Ensure Cargo.toml exists inside the fixture snapshot for --with-rust-bins
    write('ameos/Cargo.toml', '[workspace]\nmembers = []\n');
    git('add', 'ameos/Cargo.toml');
    git('commit', '-qm', 'add dummy Cargo.toml for rust-bins test');

    const result = invoke(['--profile', 'desktop-amd64', '--no-stage-packages', '--with-rust-bins'], {
      ...env,
      AMEOS_TEST_PKG_CALLS: posix(pkgCalls),
      AMEOS_TEST_CARGO_CALLS: posix(cargoCalls),
    });
    const pkgLogFile = path.join(result.work, 'packages.log');
    const pkgLogText = fs.existsSync(pkgLogFile) ? fs.readFileSync(pkgLogFile, 'utf8') : '';
    const rustLogFile = path.join(result.work, 'rust-bins.log');
    const rustLogText = fs.existsSync(rustLogFile) ? fs.readFileSync(rustLogFile, 'utf8') : '';
    assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}\n--- packages.log ---\n${pkgLogText}\n--- rust-bins.log ---\n${rustLogText}`);
    assert.equal(fs.existsSync(pkgCalls), false);
    const cargoLog = fs.readFileSync(cargoCalls, 'utf8');
    assert.match(cargoLog, /--locked --offline .*-p ame-loader/);
    assert.match(cargoLog, /--locked --offline .*-p amede/);
    const disc1 = path.join(result.work, 'obj/release/disc1');
    assert.equal(fs.existsSync(path.join(disc1, 'usr/ameos/overlay.tar')), true);
    assert.equal(fs.existsSync(path.join(disc1, 'usr/libexec/bsdinstall/local.post-configure')), true);
    assert.equal(fs.existsSync(path.join(disc1, 'usr/ameos/packages')), false);
    const profileEnv = fs.readFileSync(path.join(disc1, 'usr/ameos/profile.env'), 'utf8');
    assert.match(profileEnv, /STAGED_PACKAGES=no/);

    // Incomplete --packages-dir (missing catalog & packages) must be rejected upfront
    const incompleteRepo = path.join(temp, 'incomplete-prestaged');
    fs.mkdirSync(path.join(incompleteRepo, desktopAbi, 'Latest'), { recursive: true });
    fs.writeFileSync(path.join(incompleteRepo, desktopAbi, 'Latest/pkg.pkg'), 'stub\n');
    reject(
      invoke(['--plan', '--profile', 'desktop-amd64', '--packages-dir', posix(incompleteRepo)]),
      /missing catalog metadata|missing package archive/
    );
  });

  check('--sign-key validates path, blocks unsafe key locations, and signs CHECKSUM.SHA256/SHA512', () => {
    reject(invoke(['--plan', '--sign-key', '']), /missing value for --sign-key/);
    reject(invoke(['--plan', '--sign-key', 'relative/key.sec']), /must be an absolute path/);
    reject(invoke(['--plan', '--sign-key', posix(path.join(temp, 'missing.sec'))]), /signing key not found/);
    // Secret key inside --packages-dir must be rejected so ISO media never embeds it.
    const leakRepo = path.join(temp, 'pkg-with-key');
    fs.mkdirSync(leakRepo, { recursive: true });
    const leakedKey = path.join(leakRepo, 'release.sec');
    fs.writeFileSync(leakedKey, 'SECRET\n');
    reject(
      invoke(['--plan', '--profile', 'desktop-amd64', '--packages-dir', posix(leakRepo), '--sign-key', posix(leakedKey)]),
      /must not reside inside --packages-dir/,
    );

    const key = path.join(temp, 'release.sec');
    fs.writeFileSync(key, 'untrusted comment: sec\nSECRET\n');
    const plan = invoke(['--plan', '--sign-key', posix(key)]);
    assert.equal(plan.status, 0, plan.stderr);
    assert.match(plan.stdout, /Release signing: enabled/);

    const build = invoke(['--sign-key', posix(key)], env);
    assert.equal(build.status, 0, `${build.stdout}\n${build.stderr}`);
    assert.match(fs.readFileSync(path.join(build.work, 'artifacts/CHECKSUM.SHA256.sig'), 'utf8'), /FAKE_SIG/);
    assert.match(fs.readFileSync(path.join(build.work, 'artifacts/CHECKSUM.SHA512.sig'), 'utf8'), /FAKE_SIG/);
  });

  console.log(`${passed} checks passed; no FreeBSD compilation was performed.`);
} finally {
  // Delete only the exact fixture created above, within the resolved temp root.
  assert.equal(path.dirname(fs.realpathSync(temp)), parent);
  assert.ok(path.basename(temp).startsWith('ameos-release-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
