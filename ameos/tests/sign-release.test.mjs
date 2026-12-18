// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/sign-release.sh.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-sign-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

const scriptPath = path.join(source, 'scripts/sign-release.sh');
const script = posix(scriptPath);
const fakeSignify = path.join(temp, 'fake-signify');
const sigLog = path.join(temp, 'signify.log');

function run(args, env = {}) {
  const fullEnv = {
    ...process.env,
    AMEOS_SIGNIFY_BIN: posix(fakeSignify),
    ...env,
  };
  if (process.platform === 'win32') {
    fullEnv.PATH = `/mingw64/bin:/usr/bin:/bin:${fullEnv.PATH}`;
  }
  const result = spawnSync(shell, args, {
    cwd: path.dirname(source), encoding: 'utf8', timeout: 15000, env: fullEnv,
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
  fs.writeFileSync(fakeSignify, `#!/bin/sh
printf '%s\\n' "$*" >> "${posix(sigLog)}"
case "$1" in
-G)
  pub=; sec=
  while [ "$#" -gt 0 ]; do
    case "$1" in -p) pub=$2; shift 2;; -s) sec=$2; shift 2;; *) shift;; esac
  done
  printf 'untrusted comment: fake pub\\nPUBDATA\\n' > "$pub"
  printf 'untrusted comment: fake sec\\nSECDATA\\n' > "$sec"
  ;;
-S)
  msg=; out=
  while [ "$#" -gt 0 ]; do
    case "$1" in -m) msg=$2; shift 2;; -x) out=$2; shift 2;; *) shift;; esac
  done
  printf 'untrusted comment: signed\\nFAKESIG\\n' > "$out"
  cat "$msg" >> "$out"
  ;;
-C)
  sig=
  while [ "$#" -gt 0 ]; do
    case "$1" in -x) sig=$2; shift 2;; *) shift;; esac
  done
  grep -q '^FAKESIG$' "$sig" || exit 1
  ;;
*) exit 2 ;;
esac
`);
  fs.chmodSync(fakeSignify, 0o755);

  check('POSIX syntax, LF endings, and --plan work cleanly', () => {
    assert.equal(run(['-n', script]).status, 0);
    assert.doesNotMatch(fs.readFileSync(scriptPath, 'utf8'), /\r/);
    const plan = run([script, '--plan']);
    assert.equal(plan.status, 0, plan.stderr);
    assert.match(plan.stdout, /CHECKSUM\.SHA256 -> CHECKSUM\.SHA256\.sig/);
  });

  check('--keygen creates keypair and refuses to overwrite existing keys', () => {
    const sec = path.join(temp, 'keys/ameos.sec');
    const pub = path.join(temp, 'keys/ameos.pub');
    const r = run([script, '--keygen', '--seckey', posix(sec), '--pubkey', posix(pub)]);
    assert.equal(r.status, 0, r.stderr);
    assert.match(fs.readFileSync(sec, 'utf8'), /SECDATA/);
    assert.match(fs.readFileSync(pub, 'utf8'), /PUBDATA/);

    const r2 = run([script, '--keygen', '--seckey', posix(sec), '--pubkey', posix(pub)]);
    assert.notEqual(r2.status, 0);
    assert.match(r2.stderr, /already exists/);
  });

  check('--sign and --verify sign and validate CHECKSUM.SHA256 and CHECKSUM.SHA512 atomically', () => {
    const art = path.join(temp, 'artifacts');
    fs.mkdirSync(art, { recursive: true });
    fs.writeFileSync(path.join(art, 'CHECKSUM.SHA256'), 'SHA256 (AmeOS-0.3-dev-amd64-disc1.iso) = deadbeef\n');
    fs.writeFileSync(path.join(art, 'CHECKSUM.SHA512'), 'SHA512 (AmeOS-0.3-dev-amd64-disc1.iso) = cafebabe\n');
    const sec = path.join(temp, 'keys/ameos.sec');
    const pub = path.join(temp, 'keys/ameos.pub');

    const rs = run([script, '--sign', '--seckey', posix(sec), '--artifacts-dir', posix(art)]);
    assert.equal(rs.status, 0, rs.stderr);
    assert.match(fs.readFileSync(path.join(art, 'CHECKSUM.SHA256.sig'), 'utf8'), /deadbeef/);
    assert.match(fs.readFileSync(path.join(art, 'CHECKSUM.SHA512.sig'), 'utf8'), /cafebabe/);
    // Zero leftover temp files
    assert.deepEqual(
      fs.readdirSync(art).filter(f => f.startsWith('.sign-release')),
      [],
    );

    const rv = run([script, '--verify', '--pubkey', posix(pub), '--artifacts-dir', posix(art)]);
    assert.equal(rv.status, 0, rv.stderr);
    assert.match(rv.stdout, /verified signatures/);

    // Tampered signature must fail verification
    fs.writeFileSync(path.join(art, 'CHECKSUM.SHA256.sig'), 'TAMPERED\n');
    const bad = run([script, '--verify', '--pubkey', posix(pub), '--artifacts-dir', posix(art)]);
    assert.notEqual(bad.status, 0);
  });

  check('rejects conflicting modes, missing inputs, and missing CHECKSUM.SHA256', () => {
    const emptyArt = path.join(temp, 'empty-art');
    fs.mkdirSync(emptyArt, { recursive: true });
    const sec = path.join(temp, 'keys/ameos.sec');
    for (const args of [
      ['--sign', '--verify'],
      ['--sign', '--artifacts-dir', posix(emptyArt)],
      ['--sign', '--seckey', posix(sec), '--artifacts-dir', posix(emptyArt)],
      ['--verify', '--pubkey', posix(path.join(temp, 'missing.pub')), '--artifacts-dir', posix(emptyArt)],
      ['--unknown'],
    ]) {
      const r = run([script, ...args]);
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
      assert.match(r.stderr, /sign-release:/);
    }
  });

  console.log(`\n${passed} sign-release checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-sign-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
