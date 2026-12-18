// SPDX-License-Identifier: BSD-2-Clause
// Exercise the update transaction with fake system tools and both CLI copies.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-update-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
const script = path.join(source, 'scripts/ame-update');
const overlay = path.join(source, 'overlay/usr/local/bin/ame-update');
const log = path.join(temp, 'calls');
const release = path.join(temp, 'os-release');
const missing = posix(path.join(temp, 'missing'));
const tools = path.join(temp, 'fake tools');
const tool = name => posix(path.join(tools, name));
const prefix = 'ameos-pre-update-';
const probe = ['bectl', 'check'];
const pkgCheck = ['pkg', '-N'];
const preview = ['pkg', 'upgrade', '-n'];
const listBe = ['bectl', 'list', '-H', '-C', 'creation'];
const key = 'release key.pub';
const artifacts = 'release media';
const verify = ['verify-release', '--pubkey', key, '--artifacts-dir', artifacts];
const sig256 = 'CHECKSUM.SHA256.sig';
const sig512 = 'CHECKSUM.SHA512.sig';
const signature = name => path.join(temp, artifacts, name);
let passed = 0;

function check(name, fn) {
  fn();
  console.log(`ok ${++passed} - ${name}`);
}

// Use a single trace to check argument boundaries and ordering across tools.
function stub(name, body) {
  fs.writeFileSync(path.join(tools, name), `#!/bin/sh
set -eu
{
    printf '%s' "${name}"
    printf '\\t%s' "$@"
    printf '\\n'
} >> "$TEST_LOG"
[ "$LC_ALL" = C ] || exit 99
${body}
`, { mode: 0o755 });
}

function run(args, overrides = {}, file = script) {
  fs.writeFileSync(log, '');
  const env = {
    ...process.env,
    AMEOS_OS_RELEASE: posix(release),
    AMEOS_BECTL_BIN: tool('bectl'),
    AMEOS_BE_BIN: tool('ame-be'),
    AMEOS_PKG_BIN: tool('pkg'),
    AMEOS_SIGN_RELEASE_BIN: '',
    AMEOS_SIGNIFY_BIN: tool('signify'),
    TEST_LOG: posix(log),
    TEST_ARTIFACTS: posix(path.join(temp, artifacts)),
    TEST_FAIL: '',
    ...overrides,
  };
  if (process.platform === 'win32') {
    env.PATH = '/mingw64/bin:/usr/bin:/bin';
  }
  const result = spawnSync(shell, [posix(file), ...args], {
    cwd: temp, encoding: 'utf8', timeout: 15000, env,
  });
  if (result.error) throw result.error;
  assert.equal(result.signal, null, `process interrupted: ${result.stderr}`);
  const trace = fs.readFileSync(log, 'utf8').trimEnd();
  result.calls = trace ? trace.split('\n').map(line => line.split('\t')) : [];
  return result;
}

function success(...params) {
  const result = run(...params);
  assert.equal(result.status, 0, result.stderr);
  return result;
}

function rejected(args, pattern, env, file) {
  const result = run(args, env, file);
  assert.notEqual(result.status, 0, `expected failure for ${JSON.stringify(args)}`);
  assert.match(result.stderr, pattern);
  assert.deepEqual(result.calls, []);
}

try {
  fs.mkdirSync(tools);
  stub('bectl', `case "$1" in
check)
    echo 'probe diagnostic' >&2
    [ "$TEST_FAIL" != check ]
    ;;
list)
    if [ -n "\${TEST_BE_LIST:-}" ]; then
        printf '%b' "$TEST_BE_LIST"
    else
        printf 'default\\tNR\\t/\\nunrelated-experiment\\t-\\t-\\nameos-pre-update-recent\\t-\\t-\\nameos-pre-update-old\\t-\\t-\\n'
    fi
    ;;
*) exit 2 ;;
esac`);
  stub('ame-be', `if [ "$TEST_FAIL" = "$1" ]; then exit 31; fi
if [ "$1" = status ]; then printf 'active_now=default\\n'; fi`);
  stub('pkg', `if [ "\${1:-}" = -N ]; then
    [ "$TEST_FAIL" != pkg-bootstrap ]
    exit $?
fi
if [ "$TEST_FAIL" = pkg ]; then exit 32; fi
printf 'package output\\n'`);
  stub('sign-release', `if [ "$TEST_FAIL" = helper ]; then exit 33; fi`);
  // Git Bash can mount the Windows temp directory at /tmp.
  const cwd = execFileSync(shell, ['-c', 'pwd -P'], { cwd: temp, encoding: 'utf8' }).trimEnd();
  const signify = name => ['signify', '-C', '-p', `${cwd}/${key}`, '-x', name];
  stub('signify', `[ . -ef "$TEST_ARTIFACTS" ] || exit 34
[ "$(cat "$3")" = trusted ] || exit 35
[ "$(cat "$5")" = valid ] || exit 36`);

  check('shell syntax, executable scripts, LF endings and overlay parity', () => {
    const syntax = spawnSync(shell, ['-n', posix(script)], { encoding: 'utf8' });
    assert.equal(syntax.status, 0, syntax.stderr);
    assert.deepEqual(fs.readFileSync(overlay), fs.readFileSync(script));
    for (const file of [script, overlay, fileURLToPath(import.meta.url)]) {
      assert.doesNotMatch(fs.readFileSync(file, 'utf8'), /\r/);
    }
    if (process.platform !== 'win32') {
      for (const file of [script, overlay]) assert.equal(fs.statSync(file).mode & 0o777, 0o755);
    }
  });

  check('help lists the commands without probing the system', () => {
    for (const flag of ['-h', '--help']) {
      const r = success([flag]);
      for (const name of ['Usage:', 'status', 'check', 'upgrade', 'rollback', 'verify-release']) {
        assert.ok(r.stdout.includes(name), name);
      }
      assert.deepEqual(r.calls, []);
    }
  });

  check('default status and check read PRETTY_NAME literally and preview upgrades', () => {
    const pretty = 'AmeOS $(touch injected) `touch injected` = $HOME';
    fs.writeFileSync(release, `VERSION_ID="0.3"\nPRETTY_NAME="${pretty}"\r\nOTHER=$(touch injected)\n`);
    for (const args of [[], ['status'], ['check']]) {
      const r = success(args);
      assert.equal(r.stdout, `version=${pretty}\nactive_now=default\npackage output\n`);
      assert.equal(r.stderr, '');
      assert.deepEqual(r.calls, [probe, ['ame-be', 'status'], pkgCheck, preview]);
      assert.equal(fs.existsSync(path.join(temp, 'injected')), false);
    }
  });

  check('version falls back to VERSION_ID then unknown on a non-ZFS host', () => {
    for (const [data, version] of [
      ["PRETTY_NAME=''\nVERSION_ID='0.4-dev'\n", '0.4-dev'],
      ['VERSION_ID=13.2', '13.2'],
      ['NAME=AmeOS\n# PRETTY_NAME=ignored\n', 'unknown'],
    ]) {
      fs.writeFileSync(release, data);
      const r = success(['check'], { TEST_FAIL: 'check' });
      assert.equal(r.stdout, `version=${version}\nboot_env=unavailable\npackage output\n`);
      assert.deepEqual(r.calls, [probe, pkgCheck, preview]);
    }
    const r = success([], { AMEOS_OS_RELEASE: missing, AMEOS_BECTL_BIN: missing });
    assert.match(r.stdout, /^version=unknown\nboot_env=unavailable\n/);
    assert.deepEqual(r.calls, [pkgCheck, preview]);
  });

  check('missing or unbootstrapped pkg is informational in status and fatal in check and upgrade', () => {
    const env = { AMEOS_PKG_BIN: missing };
    const st = success(['status'], env);
    assert.match(st.stdout, /^pkg=missing$/m);
    assert.deepEqual(st.calls, [probe, ['ame-be', 'status']]);
    const r = run(['check'], env);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /pkg is not installed\/bootstrapped/);
    assert.deepEqual(r.calls, st.calls);
    rejected(['upgrade'], /pkg is not installed\/bootstrapped/, env);
    rejected(['upgrade', '--no-be', '--dry-run'], /pkg is not installed\/bootstrapped/, env);

    // Base-system pkg shim present, but `pkg -N` fails because pkg is not bootstrapped yet.
    const unboot = { TEST_FAIL: 'pkg-bootstrap' };
    const stShim = success(['status'], unboot);
    assert.match(stShim.stdout, /^pkg=missing$/m);
    assert.deepEqual(stShim.calls, [probe, ['ame-be', 'status'], pkgCheck]);
    const chkShim = run(['check'], unboot);
    assert.notEqual(chkShim.status, 0);
    assert.match(chkShim.stderr, /pkg is not installed\/bootstrapped/);
    assert.deepEqual(chkShim.calls, [probe, ['ame-be', 'status'], pkgCheck]);
    const upShim = run(['upgrade', '--no-be', '--dry-run'], unboot);
    assert.notEqual(upShim.status, 0);
    assert.match(upShim.stderr, /pkg is not installed\/bootstrapped/);
    assert.deepEqual(upShim.calls, [pkgCheck]);
  });

  check('status and check propagate helper and package preview failures', () => {
    const st = run(['status'], { TEST_FAIL: 'status' });
    assert.equal(st.status, 31);
    assert.deepEqual(st.calls, [probe, ['ame-be', 'status']]);
    const r = run(['check'], { TEST_FAIL: 'pkg' });
    assert.equal(r.status, 32);
    assert.deepEqual(r.calls, [probe, ['ame-be', 'status'], pkgCheck, preview]);
  });

  check('default upgrade creates a UTC snapshot before interactive pkg and prints recovery steps', () => {
    const utc = () => new Date().toISOString().slice(0, 19).replace(/[-:]/g, '').replace('T', '-');
    const before = utc();
    const r = success(['upgrade'], { TZ: 'UTC+9' });
    const after = utc();
    const name = r.calls[2][2];
    assert.match(name, /^ameos-pre-update-\d{8}-\d{6}$/);
    assert.ok(name >= prefix + before && name <= prefix + after, name);
    assert.deepEqual(r.calls, [pkgCheck, probe, ['ame-be', 'snapshot', name], ['pkg', 'upgrade']]);
    assert.ok(r.stdout.endsWith(`ame-update rollback ${name}\n`));
  });

  check('custom snapshot, noninteractive upgrade and prefix-scoped prune run in order', () => {
    const name = 'abc_DEF.:+-' + '1'.repeat(53);
    assert.equal(name.length, 64);
    const r = success(['upgrade', '--keep-be', '2', '--yes', '--be-name', name]);
    assert.deepEqual(r.calls, [
      pkgCheck, probe, ['ame-be', 'snapshot', name], ['pkg', 'upgrade', '-y'],
      ['ame-be', 'prune', '--keep', '2', '--prefix', prefix],
    ]);
    assert.ok(r.stdout.includes(`ame-update rollback ${name}`));
  });

  check('dry-run accounts for planned pre-update snapshots in prune preview and omits pkg execution', () => {
    // Non-prefix custom --be-name does not occupy a pre-update retention slot -> delegates directly to ame-be prune.
    const r = success(['upgrade', '--dry-run', '--yes', '--be-name', 'safe', '--keep-be', '1']);
    assert.deepEqual(r.calls, [
      pkgCheck, probe, ['ame-be', 'snapshot', 'safe', '--dry-run'],
      ['ame-be', 'prune', '--keep', '1', '--prefix', prefix, '--dry-run'],
    ]);
    assert.match(r.stdout, /would run: .*pkg upgrade -y$/m);

    // Default pre-update snapshot WOULD take slot #1 under --keep-be 1, so BOTH existing pre-update BEs would be pruned.
    const proj = success(['upgrade', '--dry-run', '--keep-be', '1']);
    assert.match(proj.stdout, /would destroy: .*bectl destroy ameos-pre-update-recent/);
    assert.match(proj.stdout, /would destroy: .*bectl destroy ameos-pre-update-old/);
    assert.doesNotMatch(proj.stdout, /unrelated-experiment/);

    // Under --keep-be 2, planned snapshot takes slot #1, recent takes slot #2, only old is pruned.
    const proj2 = success(['upgrade', '--dry-run', '--keep-be', '2']);
    assert.doesNotMatch(proj2.stdout, /ameos-pre-update-recent/);
    assert.match(proj2.stdout, /would destroy: .*bectl destroy ameos-pre-update-old/);

    const plain = success(['upgrade', '--no-be', '--dry-run']);
    assert.match(plain.stdout, /would run: .*pkg upgrade$/m);
    assert.deepEqual(plain.calls, [pkgCheck]);
  });

  check('snapshot failure blocks pkg, pkg failure blocks prune, prune failure propagates', () => {
    const args = ['upgrade', '--be-name', 'before', '--keep-be', '3'];
    const calls = [pkgCheck, probe, ['ame-be', 'snapshot', 'before'], ['pkg', 'upgrade'],
      ['ame-be', 'prune', '--keep', '3', '--prefix', prefix]];
    for (const [failure, status, count] of [['snapshot', 31, 3], ['pkg', 32, 4], ['prune', 31, 5]]) {
      const r = run(args, { TEST_FAIL: failure });
      assert.equal(r.status, status);
      assert.deepEqual(r.calls, calls.slice(0, count));
      assert.equal(r.stdout.includes('ame-update rollback before'), failure !== 'snapshot');
    }
  });

  check('missing ame-be blocks a supported upgrade and rollback', () => {
    const env = { AMEOS_BE_BIN: missing };
    const r = run(['upgrade'], env);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /ame-be not found/);
    assert.deepEqual(r.calls, [pkgCheck, probe]);
    const rb = run(['rollback'], env);
    assert.notEqual(rb.status, 0);
    assert.match(rb.stderr, /ame-be not found/);
    assert.deepEqual(rb.calls, [listBe]);
    rejected(['rollback', 'explicit-be'], /ame-be not found/, env);
  });

  check('--no-be bypasses BE tools and omits the warning and recovery hint', () => {
    const r = success(['upgrade', '--no-be', '--yes'], { AMEOS_BE_BIN: missing });
    assert.deepEqual(r.calls, [pkgCheck, ['pkg', 'upgrade', '-y']]);
    assert.equal(r.stderr, '');
    assert.doesNotMatch(r.stdout, /rollback/);
  });

  check('missing or unsupported bectl warns by default and fails for explicit BE requests', () => {
    for (const [env, calls] of [[{ AMEOS_BECTL_BIN: missing }, [pkgCheck]], [{ TEST_FAIL: 'check' }, [pkgCheck, probe]]]) {
      const r = success(['upgrade'], env);
      assert.deepEqual(r.calls, [...calls, ['pkg', 'upgrade']]);
      assert.match(r.stderr, /warning: .*skipped.*non-ZFS/i);
      assert.doesNotMatch(r.stdout, /rollback/);
      for (const args of [['--be-name', 'before'], ['--keep-be', '2']]) {
        const bad = run(['upgrade', ...args], env);
        assert.notEqual(bad.status, 0);
        assert.match(bad.stderr, /ZFS .*unavailable/);
        assert.deepEqual(bad.calls, calls);
      }
    }
  });

  check('unsafe names are rejected before invoking any tools', () => {
    for (const name of ['', '-bad', 'two..dots', 'a/b', 'a b', 'x;y', 'x\nz', 'é', 'x'.repeat(65)]) {
      rejected(['upgrade', '--be-name', name], /ame-update:/);
      rejected(['rollback', name], /ame-update:/);
    }
  });

  check('invalid counts, incompatible options and unexpected arguments fail before probing', () => {
    for (const n of ['', '0', '01', '-1', '+2', '1.2', 'many']) {
      rejected(['upgrade', '--keep-be', n], /--keep-be/);
    }
    for (const args of [
      ['unknown'], ['status', 'extra'], ['check', '--yes'], ['upgrade', '--be-name'],
      ['upgrade', '--keep-be'], ['upgrade', '--no-be', '--be-name', 'before'],
      ['upgrade', '--keep-be', '1', '--no-be'], ['upgrade', '--temp'], ['upgrade', 'extra'],
      ['rollback', 'one', 'two'], ['rollback', '--yes'], ['verify-release', '--unknown'],
    ]) rejected(args, /ame-update:/);
  });

  check('automatic rollback targets newest pre-update BE, skips unrelated BEs, and preserves explicit rollback', () => {
    // Explicit name delegates directly without probing pkg or bectl.
    for (const args of [['old'], ['old', '--temp', '--dry-run']]) {
      const r = success(['rollback', ...args], { AMEOS_PKG_BIN: missing, AMEOS_BECTL_BIN: missing });
      assert.deepEqual(r.calls, [['ame-be', 'rollback', ...args]]);
    }
    // Automatic rollback ignores newer unrelated-experiment BE and picks ameos-pre-update-recent.
    for (const extra of [[], ['--temp'], ['--dry-run']]) {
      const r = success(['rollback', ...extra], { AMEOS_PKG_BIN: missing });
      assert.deepEqual(r.calls, [listBe, ['ame-be', 'rollback', 'ameos-pre-update-recent', ...extra]]);
    }
    // Automatic rollback fails cleanly when no inactive ameos-pre-update-* BE exists.
    const noMatch = run(['rollback'], { TEST_BE_LIST: 'default\\tNR\\t/\\nunrelated-experiment\\t-\\t-\\n' });
    assert.notEqual(noMatch.status, 0);
    assert.match(noMatch.stderr, /no inactive ameos-pre-update-\* boot environment/);
    assert.deepEqual(noMatch.calls, [listBe]);
    assert.equal(run(['rollback', 'old'], { TEST_FAIL: 'rollback' }).status, 31);
  });

  check('real ame-be previews creation, scoped pruning and temporary rollback without writes', () => {
    const env = { AMEOS_BE_BIN: posix(path.join(source, 'scripts/ame-be')) };
    const up = success(['upgrade', '--be-name', 'before', '--keep-be', '1', '--dry-run'], env);
    assert.deepEqual(up.calls, [pkgCheck, probe, listBe, listBe]);
    assert.match(up.stdout, /would run: .*bectl create before/);
    assert.match(up.stdout, /would destroy: .*bectl destroy ameos-pre-update-old/);
    const back = success(['rollback', '--temp', '--dry-run'], env);
    assert.deepEqual(back.calls, [listBe, listBe]);
    assert.match(back.stdout, /bectl activate -t ameos-pre-update-recent/);
  });

  fs.mkdirSync(path.join(temp, artifacts));
  fs.writeFileSync(path.join(temp, key), 'trusted\n');
  fs.writeFileSync(path.join(temp, artifacts, key), 'untrusted\n');
  const helper = { AMEOS_SIGN_RELEASE_BIN: tool('sign-release') };

  check('verification validates both input paths before choosing a helper', () => {
    for (const args of [
      [], ['--pubkey'], ['--pubkey', key], ['--artifacts-dir', artifacts],
      ['--pubkey', key, '--artifacts-dir'], ['--pubkey', missing, '--artifacts-dir', artifacts],
      ['--pubkey', artifacts, '--artifacts-dir', artifacts], ['--pubkey', key, '--artifacts-dir', key],
      ['--pubkey', key, '--artifacts-dir', missing], [...verify.slice(1), 'extra'],
    ]) rejected(['verify-release', ...args], /ame-update:/, helper);
  });

  check('explicit signing helper takes priority and its failure never falls through', () => {
    const expected = [['sign-release', '--verify', ...verify.slice(1)]];
    assert.deepEqual(success(verify, helper).calls, expected);
    const r = run(verify, { ...helper, TEST_FAIL: 'helper' });
    assert.equal(r.status, 33);
    assert.deepEqual(r.calls, expected);
    rejected(verify, /sign-release not found/, { AMEOS_SIGN_RELEASE_BIN: missing });
  });

  check('overlay requires signify and a nonempty SHA256 signature', () => {
    rejected(verify, /CHECKSUM\.SHA256\.sig/, {}, overlay);
    fs.writeFileSync(signature(sig256), '');
    rejected(verify, /CHECKSUM\.SHA256\.sig/, {}, overlay);
    fs.writeFileSync(signature(sig256), 'valid\n');
    rejected(verify, /signify not found/, { AMEOS_SIGNIFY_BIN: missing }, overlay);
  });

  check('source delegates to sibling sign-release.sh and overlay verifies directly in artifacts-dir', () => {
    for (const file of [script, overlay]) {
      const one = success(verify, {}, file);
      assert.deepEqual(one.calls, [signify(sig256)]);
      assert.match(one.stdout, file === script ? /sign-release: verified/ : /ame-update: verified/);
    }
    fs.writeFileSync(signature(sig512), 'valid\n');
    for (const file of [script, overlay]) {
      const both = success(verify, {}, file);
      assert.deepEqual(both.calls, [signify(sig256), signify(sig512)]);
    }
  });

  check('invalid signatures fail verification and SHA256 failure stops before SHA512', () => {
    for (const sig of [sig512, sig256]) {
      fs.writeFileSync(signature(sig), 'tampered\n');
      for (const file of [script, overlay]) {
        const r = run(verify, {}, file);
        assert.equal(r.status, 36);
        assert.deepEqual(r.calls, sig === sig256 ? [signify(sig256)] : [signify(sig256), signify(sig512)]);
        assert.doesNotMatch(r.stdout, /verified/);
      }
      fs.writeFileSync(signature(sig), 'valid\n');
    }
  });

  console.log(`\n${passed} ame-update checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-update-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
