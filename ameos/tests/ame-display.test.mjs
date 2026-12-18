// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/ame-display and overlay parity.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-display-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

const scriptPath = path.join(source, 'scripts/ame-display');
const overlayPath = path.join(source, 'overlay/usr/local/bin/ame-display');
const script = posix(scriptPath);
const sysWf = path.join(temp, 'sys/wayfire-amede.ini');
const sysBase = '# System\n[core]\nplugins = autostart move resize decoration\n\n[autostart]\namede = amede\n';

function run(args, env = {}) {
  const fullEnv = {
    ...process.env,
    AMEOS_WAYFIRE_DEFAULT: posix(sysWf),
    WAYFIRE_CONFIG_FILE: '',
    AMEOS_WLR_RANDR_BIN: posix(path.join(temp, 'missing-wlr-randr')),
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
  fs.mkdirSync(path.dirname(sysWf), { recursive: true });
  fs.writeFileSync(sysWf, sysBase);

  check('POSIX syntax, LF endings, and overlay parity for ame-display', () => {
    assert.equal(run(['-n', script]).status, 0);
    assert.equal(Buffer.compare(fs.readFileSync(scriptPath), fs.readFileSync(overlayPath)), 0,
      'overlay/usr/local/bin/ame-display drifted from scripts/ame-display');
    assert.doesNotMatch(fs.readFileSync(scriptPath, 'utf8'), /\r/);
  });

  check('--dry-run and status are read-only and report auto-detect by default', () => {
    const cfg = path.join(temp, 'dry-cfg');
    const st = run([script, 'status'], { XDG_CONFIG_HOME: posix(cfg) });
    assert.equal(st.status, 0, st.stderr);
    assert.match(st.stdout, /auto-detect all outputs/);
    assert.equal(fs.existsSync(cfg), false);

    const dry = run([script, 'set', 'DP-1', '--mode', '2560x1440@144', '--scale', '1.25', '--dry-run'], {
      XDG_CONFIG_HOME: posix(cfg),
    });
    assert.equal(dry.status, 0, dry.stderr);
    assert.match(dry.stdout, /would update \[output:DP-1\]/);
    assert.equal(fs.existsSync(cfg), false);
  });

  check('set bootstraps wayfire.ini, configures multi-monitor + HiDPI scale, applies via wlr-randr, and resets cleanly', () => {
    const cfg = path.join(temp, 'multi-cfg');
    const fakeWlr = path.join(temp, 'fake-wlr-randr');
    const wlrLog = path.join(temp, 'wlr.log');
    fs.writeFileSync(fakeWlr, `#!/bin/sh
if [ "$#" -eq 0 ]; then
  echo 'eDP-1 "Built-in" 2560x1600'
  echo 'DP-1 "External" 1920x1080'
  exit 0
fi
printf '%s\\n' "$*" >> "${posix(wlrLog)}"
`);
    fs.chmodSync(fakeWlr, 0o755);

    const r1 = run([
      script, 'set', 'eDP-1', '--mode', '2560x1600@60', '--scale', '1.5',
      '--position', '0,0', '--transform', 'normal', '--apply',
    ], {
      XDG_CONFIG_HOME: posix(cfg),
      WAYFIRE_CONFIG_FILE: posix(sysWf),
      AMEOS_WLR_RANDR_BIN: posix(fakeWlr),
    });
    assert.equal(r1.status, 0, r1.stderr);
    assert.equal(fs.readFileSync(sysWf, 'utf8'), sysBase);
    assert.equal(
      fs.readFileSync(wlrLog, 'utf8').trim(),
      '--output eDP-1 --mode 2560x1600@60 --scale 1.5 --pos 0,0 --transform normal',
    );

    // Add second monitor with fractional refresh rate -> Wayfire persists integer mHz while wlr-randr gets Hz
    const r2 = run([script, 'set', 'DP-1', '--mode', '1920x1080@59.94', '--position', '1707,0', '--apply'], {
      XDG_CONFIG_HOME: posix(cfg),
      WAYFIRE_CONFIG_FILE: posix(sysWf),
      AMEOS_WLR_RANDR_BIN: posix(fakeWlr),
    });
    assert.equal(r2.status, 0, r2.stderr);

    const wf = fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8');
    assert.match(wf, /\[output:eDP-1\]\nmode = 2560x1600@60\nscale = 1\.5\nposition = 0,0\ntransform = normal/);
    assert.match(wf, /\[output:DP-1\]\nmode = 1920x1080@59940\nposition = 1707,0/);
    assert.match(wf, /amede = amede/);

    // Switch DP-1 back to auto with --apply -> passes --preferred to wlr-randr and persists mode = auto
    const rAuto = run([script, 'set', 'DP-1', '--mode', 'auto', '--apply'], {
      XDG_CONFIG_HOME: posix(cfg),
      WAYFIRE_CONFIG_FILE: posix(sysWf),
      AMEOS_WLR_RANDR_BIN: posix(fakeWlr),
    });
    assert.equal(rAuto.status, 0, rAuto.stderr);
    const wfAfterAuto = fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8');
    assert.match(wfAfterAuto, /\[output:DP-1\]\nmode = auto\nposition = 1707,0/);
    const wlrLines = fs.readFileSync(wlrLog, 'utf8').trim().split('\n');
    assert.equal(wlrLines[1], '--output DP-1 --mode 1920x1080@59.94 --pos 1707,0');
    assert.equal(wlrLines[2], '--output DP-1 --preferred');

    // status reads both outputs even while WAYFIRE_CONFIG_FILE points to system default
    const st = run([script, 'status'], {
      XDG_CONFIG_HOME: posix(cfg),
      WAYFIRE_CONFIG_FILE: posix(sysWf),
      AMEOS_WLR_RANDR_BIN: posix(fakeWlr),
    });
    assert.equal(st.status, 0, st.stderr);
    assert.match(st.stdout, /eDP-1\s+mode=2560x1600@60\s+scale=1\.5\s+position=0,0\s+transform=normal/);
    assert.match(st.stdout, /DP-1\s+mode=auto\s+scale=1\.0\s+position=1707,0\s+transform=normal/);

    // Updating eDP-1 scale preserves mode/position/transform and is idempotent
    const r3 = run([script, 'set', 'eDP-1', '--scale', '1.25'], { XDG_CONFIG_HOME: posix(cfg) });
    assert.equal(r3.status, 0, r3.stderr);
    const once = fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8');
    assert.match(once, /\[output:eDP-1\]\nmode = 2560x1600@60\nscale = 1\.25\nposition = 0,0\ntransform = normal/);
    const r4 = run([script, 'set', 'eDP-1', '--scale', '1.25'], { XDG_CONFIG_HOME: posix(cfg) });
    assert.equal(r4.status, 0, r4.stderr);
    assert.equal(fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8'), once);

    // reset removes ONLY [output:DP-1]
    const rr = run([script, 'reset', 'DP-1'], { XDG_CONFIG_HOME: posix(cfg) });
    assert.equal(rr.status, 0, rr.stderr);
    const afterReset = fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8');
    assert.doesNotMatch(afterReset, /\[output:DP-1\]/);
    assert.match(afterReset, /\[output:eDP-1\]/);
  });

  check('rejects invalid outputs, modes, out-of-range scales, positions, and transforms', () => {
    const cfg = path.join(temp, 'bad-cfg');
    for (const args of [
      ['set'],
      ['set', 'DP-1'],
      ['set', '../bad', '--scale', '1.0'],
      ['set', 'DP-1', '--mode', 'notamode'],
      ['set', 'DP-1', '--scale', '0.2'],
      ['set', 'DP-1', '--scale', '4.5'],
      ['set', 'DP-1', '--position', 'abc,0'],
      ['set', 'DP-1', '--transform', '45'],
      ['reset'],
      ['status', '--scale', '1.5'],
    ]) {
      const r = run([script, ...args], { XDG_CONFIG_HOME: posix(cfg) });
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
      assert.match(r.stderr, /ame-display:/);
    }
    assert.equal(fs.existsSync(cfg), false);
  });

  console.log(`\n${passed} ame-display checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-display-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
