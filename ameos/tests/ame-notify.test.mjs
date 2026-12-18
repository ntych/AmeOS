// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/ame-notify and overlay parity.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-notify-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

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
  const scriptPath = path.join(source, 'scripts/ame-notify');
  const overlayPath = path.join(source, 'overlay/usr/local/bin/ame-notify');
  const script = posix(scriptPath);

  check('POSIX shell syntax is valid and overlay copy matches scripts/ame-notify', () => {
    const r = run(['-n', script]);
    assert.equal(r.status, 0, r.stderr);
    const a = fs.readFileSync(scriptPath);
    const b = fs.readFileSync(overlayPath);
    assert.equal(Buffer.compare(a, b), 0, 'overlay/usr/local/bin/ame-notify drifted from scripts/ame-notify');
  });

  check('--help prints Usage and exits 0', () => {
    const r = run([script, '--help']);
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /Usage:/);
  });

  check('publishes sanitized atomic .msg into XDG_RUNTIME_DIR/amede-notify.d', () => {
    const runtimeDir = path.join(temp, 'runtime');
    fs.mkdirSync(runtimeDir);
    const r = run([script, '-u', 'CRITICAL', 'Disk | Alert\nLine2', 'Body\twith\nnewline|pipe'], {
      XDG_RUNTIME_DIR: posix(runtimeDir),
      XDG_CONFIG_HOME: '',
    });
    assert.equal(r.status, 0, r.stderr);
    const spoolDir = path.join(runtimeDir, 'amede-notify.d');
    const files = fs.readdirSync(spoolDir);
    assert.equal(files.length, 1);
    assert.ok(!files[0].startsWith('.'), `expected visible .msg, got ${files[0]}`);
    assert.ok(files[0].endsWith('.msg'));
    const content = fs.readFileSync(path.join(spoolDir, files[0]), 'utf8');
    assert.equal(content, 'critical|Disk Alert Line2|Body with newline|pipe\n');
  });

  check('falls back to XDG_CONFIG_HOME/amede/notify.d when XDG_RUNTIME_DIR is empty', () => {
    const cfgDir = path.join(temp, 'config');
    fs.mkdirSync(cfgDir);
    const r = run([script, '--', '-Leading Dash Title'], {
      XDG_RUNTIME_DIR: '',
      XDG_CONFIG_HOME: posix(cfgDir),
    });
    assert.equal(r.status, 0, r.stderr);
    const spoolDir = path.join(cfgDir, 'amede/notify.d');
    const files = fs.readdirSync(spoolDir);
    assert.equal(files.length, 1);
    const content = fs.readFileSync(path.join(spoolDir, files[0]), 'utf8');
    assert.equal(content, 'normal|-Leading Dash Title|\n');
  });

  check('rejects invalid urgency, missing/empty title, and extra arguments', () => {
    const runtimeDir = path.join(temp, 'runtime-bad');
    fs.mkdirSync(runtimeDir);
    const env = { XDG_RUNTIME_DIR: posix(runtimeDir) };
    for (const args of [
      ['-u', 'urgent', 'Title'],
      ['-u'],
      [],
      ['   \n\t  '],
      ['| |'],
      ['Title', 'Body', 'Extra'],
      ['--unknown', 'Title'],
    ]) {
      const r = run([script, ...args], env);
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
    }
  });

  console.log(`\n${passed} ame-notify checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-notify-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
