// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/ports/build-pkgs.sh and native FreeBSD .pkg recipes.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-ports-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

const scriptPath = path.join(source, 'ports/build-pkgs.sh');
const script = posix(scriptPath);

function run(args, env = {}) {
  const fullEnv = { ...process.env, ...env };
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
  check('POSIX syntax, LF endings, --plan, and --validate pass for all 4 recipes', () => {
    assert.equal(run(['-n', script]).status, 0);
    assert.doesNotMatch(fs.readFileSync(scriptPath, 'utf8'), /\r/);

    const plan = run([script, '--plan']);
    assert.equal(plan.status, 0, plan.stderr);
    assert.match(plan.stdout, /Version:\s+0\.3\.dev/);
    assert.match(plan.stdout, /ameos-themes \(3 files\)/);
    assert.match(plan.stdout, /ameos-base \(4 files\)/);
    assert.match(plan.stdout, /ameos-loader \(2 files\)/);
    assert.match(plan.stdout, /ameos-desktop \(10 files\)/);

    const val = run([script, '--validate']);
    assert.equal(val.status, 0, val.stderr);
    assert.match(val.stdout, /valid recipe: ameos-themes/);
    assert.match(val.stdout, /valid recipe: ameos-base/);
    assert.match(val.stdout, /valid recipe: ameos-loader/);
    assert.match(val.stdout, /valid recipe: ameos-desktop/);
  });

  check('--stage-only stages all 4 packages with rendered +MANIFEST and verified plist files', () => {
    const out = path.join(temp, 'stage-out');
    const fakeLoader = path.join(temp, 'fake-ame-loader');
    const fakeAmede = path.join(temp, 'fake-amede');
    fs.writeFileSync(fakeLoader, 'ELF-LOADER-STUB');
    fs.writeFileSync(fakeAmede, 'ELF-AMEDE-STUB');

    const r = run([
      script, '--stage-only', '--outdir', posix(out),
      '--version', '0.3.1', '--abi', 'FreeBSD:16:amd64',
      '--loader-bin', posix(fakeLoader),
      '--desktop-bin', posix(fakeAmede),
    ]);
    assert.equal(r.status, 0, r.stderr);

    for (const pkg of ['ameos-themes', 'ameos-base', 'ameos-loader', 'ameos-desktop']) {
      const m = fs.readFileSync(path.join(out, `stage/${pkg}/+MANIFEST`), 'utf8');
      assert.match(m, /version: "0\.3\.1"/);
      assert.doesNotMatch(m, /@[A-Z0-9_]+@/);
    }
    assert.equal(
      Buffer.compare(
        fs.readFileSync(path.join(out, 'stage/ameos-base/root/usr/local/bin/ame-update')),
        fs.readFileSync(path.join(source, 'scripts/ame-update')),
      ),
      0,
    );
    assert.equal(
      Buffer.compare(
        fs.readFileSync(path.join(out, 'stage/ameos-base/root/usr/local/sbin/ame-be')),
        fs.readFileSync(path.join(source, 'scripts/ame-be')),
      ),
      0,
    );
    assert.equal(
      fs.readFileSync(path.join(out, 'stage/ameos-loader/root/usr/local/sbin/ame-loader'), 'utf8'),
      'ELF-LOADER-STUB',
    );
    assert.equal(
      fs.readFileSync(path.join(out, 'stage/ameos-desktop/root/usr/local/bin/amede'), 'utf8'),
      'ELF-AMEDE-STUB',
    );
    assert.equal(
      Buffer.compare(
        fs.readFileSync(path.join(out, 'stage/ameos-themes/root/usr/local/share/ameos/themes/oled.theme')),
        fs.readFileSync(path.join(source, 'themes/oled.theme')),
      ),
      0,
    );
  });

  check('--build --pkg-repo invokes pkg create for each package and pkg repo with signing key', () => {
    const out = path.join(temp, 'build-out');
    const fakeLoader = path.join(temp, 'bin-loader');
    const fakeAmede = path.join(temp, 'bin-amede');
    const fakeKey = path.join(temp, 'repo.key');
    const fakePkg = path.join(temp, 'fake-pkg');
    const pkgLog = path.join(temp, 'pkg.log');
    fs.writeFileSync(fakeLoader, 'BIN1');
    fs.writeFileSync(fakeAmede, 'BIN2');
    fs.writeFileSync(fakeKey, 'TESTKEY');
    fs.writeFileSync(fakePkg, `#!/bin/sh\nprintf '%s\\n' "$*" >> "${posix(pkgLog)}"\nexit 0\n`);
    fs.chmodSync(fakePkg, 0o755);

    const r = run([
      script, '--build', '--pkg-repo', '--sign-key', posix(fakeKey),
      '--outdir', posix(out),
      '--loader-bin', posix(fakeLoader),
      '--desktop-bin', posix(fakeAmede),
    ], { AMEOS_PKG_BIN: posix(fakePkg) });
    assert.equal(r.status, 0, r.stderr);

    const lines = fs.readFileSync(pkgLog, 'utf8').trim().split(/\r?\n/);
    assert.equal(lines.length, 5);
    assert.match(lines[0], /^create -M .*ameos-themes\/\+MANIFEST -p .* -r .* -o .*\/packages$/);
    assert.match(lines[1], /^create -M .*ameos-base\/\+MANIFEST -p .* -r .* -o .*\/packages$/);
    assert.match(lines[2], /^create -M .*ameos-loader\/\+MANIFEST -p .* -r .* -o .*\/packages$/);
    assert.match(lines[3], /^create -M .*ameos-desktop\/\+MANIFEST -p .* -r .* -o .*\/packages$/);
    assert.match(lines[4], /^repo .*\/packages .*repo\.key$/);
  });

  check('rejects invalid versions, unknown packages, missing --outdir, and missing binaries', () => {
    for (const args of [
      ['--plan', '--version', '0.3-dev'],
      ['--plan', '--packages', 'bogus-pkg'],
      ['--stage-only'],
      ['--plan', '--sign-key', posix(path.join(temp, 'k'))],
      ['--stage-only', '--packages', 'ameos-loader', '--outdir', posix(path.join(temp, 'nobin')), '--loader-bin', posix(path.join(temp, 'absent'))],
    ]) {
      const r = run([script, ...args]);
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
      assert.match(r.stderr, /build-pkgs:/);
    }
  });

  console.log(`\n${passed} ports-pkg checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-ports-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
