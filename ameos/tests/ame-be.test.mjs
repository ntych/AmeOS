// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/ame-be and overlay parity.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-be-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

const scriptPath = path.join(source, 'scripts/ame-be');
const overlayPath = path.join(source, 'overlay/usr/local/sbin/ame-be');
const script = posix(scriptPath);
const fakeBectl = path.join(temp, 'fake-bectl');
const beLog = path.join(temp, 'bectl.log');
const beFixture = path.join(temp, 'be-list.tsv');

function run(args, env = {}) {
  const fullEnv = {
    ...process.env,
    AMEOS_BECTL_BIN: posix(fakeBectl),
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
  // Fixture ordered newest-first as returned by `bectl list -H -C creation`,
  // including two same-minute BEs (`ameos-alpha` newer than `ameos-zeta`) to
  // verify creation order is preserved rather than broken by name sorting.
  fs.writeFileSync(beFixture,
    'ameos-20261218\tNR\t/\t2.1G\t2026-12-18 08:00\n' +
    'ameos-alpha\t-\t-\t1.4G\t2026-12-01 09:30\n' +
    'ameos-zeta\t-\t-\t1.2G\t2026-12-01 09:30\n' +
    'default\t-\t-\t512M\t2026-10-01 10:00\n');
  fs.writeFileSync(fakeBectl, `#!/bin/sh
case "$1" in
list)
  if [ "\${2:-}" = -H ] && [ "\${3:-}" = -C ] && [ "\${4:-}" = creation ]; then
    cat "${posix(beFixture)}"
  elif [ "$#" -eq 1 ]; then
    printf 'BE Active Mount Space Created\\n'
    cat "${posix(beFixture)}"
  else
    echo "unexpected bectl list args: $*" >&2
    exit 3
  fi
  ;;
check) exit 0 ;;
create|activate|destroy)
  printf '%s\\n' "$*" >> "${posix(beLog)}"
  ;;
*) exit 2 ;;
esac
`);
  fs.chmodSync(fakeBectl, 0o755);

  check('POSIX syntax, LF endings, and overlay parity for ame-be', () => {
    assert.equal(run(['-n', script]).status, 0);
    assert.equal(Buffer.compare(fs.readFileSync(scriptPath), fs.readFileSync(overlayPath)), 0,
      'overlay/usr/local/sbin/ame-be drifted from scripts/ame-be');
    assert.doesNotMatch(fs.readFileSync(scriptPath, 'utf8'), /\r/);
  });

  check('status, list, and doctor report active BE and loader state cleanly', () => {
    const st = run([script, 'status']);
    assert.equal(st.status, 0, st.stderr);
    assert.match(st.stdout, /^active_now=ameos-20261218$/m);
    assert.match(st.stdout, /^active_reboot=ameos-20261218$/m);
    assert.match(st.stdout, /^active_temp=none$/m);
    assert.match(st.stdout, /^total=4$/m);

    const doc = run([script, 'doctor'], {
      AMEOS_LOADER_RC: posix(path.join(source, 'overlay/etc/rc.d/ame-loader')),
    });
    assert.equal(doc.status, 0, doc.stderr);
    assert.match(doc.stdout, /^bectl=ok$/m);
    assert.match(doc.stdout, /^ame_loader_rc=present/m);
  });

  check('snapshot creates and optionally activates (including --temp) while rejecting duplicates', () => {
    fs.writeFileSync(beLog, '');
    const dry = run([script, 'snapshot', 'ameos-test-1', '--activate', '--temp', '--dry-run']);
    assert.equal(dry.status, 0, dry.stderr);
    assert.match(dry.stdout, /would run: .*create ameos-test-1/);
    assert.match(dry.stdout, /would run: .*activate -t ameos-test-1/);
    assert.equal(fs.readFileSync(beLog, 'utf8'), '');

    const real = run([script, 'snapshot', 'ameos-test-1', '--activate', '--temp']);
    assert.equal(real.status, 0, real.stderr);
    assert.equal(fs.readFileSync(beLog, 'utf8'), 'create ameos-test-1\nactivate -t ameos-test-1\n');

    const badTemp = run([script, 'snapshot', 'ameos-test-2', '--temp']);
    assert.notEqual(badTemp.status, 0);
    assert.match(badTemp.stderr, /requires --activate/);

    const dup = run([script, 'snapshot', 'ameos-20261218']);
    assert.notEqual(dup.status, 0);
    assert.match(dup.stderr, /already exists/);
  });

  check('rollback selects newest inactive BE by -C creation order (breaking same-minute ties)', () => {
    fs.writeFileSync(beLog, '');
    const r1 = run([script, 'rollback']);
    assert.equal(r1.status, 0, r1.stderr);
    assert.equal(fs.readFileSync(beLog, 'utf8'), 'activate ameos-alpha\n');

    fs.writeFileSync(beLog, '');
    const r2 = run([script, 'rollback', 'default', '--temp']);
    assert.equal(r2.status, 0, r2.stderr);
    assert.equal(fs.readFileSync(beLog, 'utf8'), 'activate -t default\n');
  });

  check('prune preserves -C creation order, omits -o by default, and never destroys active NR/T BEs', () => {
    fs.writeFileSync(beLog, '');
    const r = run([script, 'prune', '--keep', '2', '--prefix', 'ameos-']);
    assert.equal(r.status, 0, r.stderr);
    // Matching ameos-*: 20261218 (NR), ameos-alpha (kept), ameos-zeta (destroyed without -o); `default` untouched!
    assert.equal(fs.readFileSync(beLog, 'utf8'), 'destroy ameos-zeta\n');

    fs.writeFileSync(beLog, '');
    const rOpt = run([script, 'prune', '--keep', '2', '--prefix', 'ameos-', '--destroy-origin']);
    assert.equal(rOpt.status, 0, rOpt.stderr);
    assert.equal(fs.readFileSync(beLog, 'utf8'), 'destroy -o ameos-zeta\n');

    // Even with --keep 1 when oldest BE is marked N, active BE must never be destroyed
    fs.writeFileSync(beFixture,
      'ameos-new\tR\t-\t1G\t2026-12-01 00:00\n' +
      'ameos-old\tN\t/\t1G\t2026-01-01 00:00\n');
    fs.writeFileSync(beLog, '');
    const r2 = run([script, 'prune', '--keep', '1', '--prefix', 'ameos-']);
    assert.equal(r2.status, 0, r2.stderr);
    assert.match(r2.stdout, /nothing to prune/);
    assert.equal(fs.readFileSync(beLog, 'utf8'), '');
  });

  check('rejects unsafe BE names, invalid keep values, and unknown commands', () => {
    for (const args of [
      ['snapshot', '../bad'],
      ['snapshot', '-evil'],
      ['activate', 'missing-be'],
      ['prune', '--keep', '0'],
      ['prune', '--keep', 'abc'],
      ['prune', '--keep', '1', '--prefix', '../x'],
      ['unknown-cmd'],
    ]) {
      const r = run([script, ...args]);
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
      assert.match(r.stderr, /ame-be:/);
    }
  });

  console.log(`\n${passed} ame-be checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-be-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
