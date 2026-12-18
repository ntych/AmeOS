// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/ame-locale, i18n-ja.pkglist, and amede-session locale integration.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-locale-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

const scriptPath = path.join(source, 'scripts/ame-locale');
const overlayPath = path.join(source, 'overlay/usr/local/bin/ame-locale');
const script = posix(scriptPath);
const systemWf = path.join(temp, 'sys/wayfire-amede.ini');
const sysBase = '# System\n[core]\nplugins = autostart move resize decoration\n\n' +
  '[input]\nkb_layout = us,ru\nkb_options = grp:alt_shift_toggle\n\n' +
  '[autostart]\namede = amede\n';

function run(args, env = {}) {
  const fullEnv = {
    ...process.env,
    WAYFIRE_CONFIG_FILE: '',
    AMEOS_WAYFIRE_DEFAULT: posix(systemWf),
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
  fs.mkdirSync(path.dirname(systemWf), { recursive: true });
  fs.writeFileSync(systemWf, sysBase);

  check('POSIX syntax, LF endings, and overlay parity for ame-locale & i18n-ja.pkglist', () => {
    const r = run(['-n', script]);
    assert.equal(r.status, 0, r.stderr);
    assert.equal(Buffer.compare(fs.readFileSync(scriptPath), fs.readFileSync(overlayPath)), 0,
      'overlay/usr/local/bin/ame-locale drifted from scripts/ame-locale');
    assert.doesNotMatch(fs.readFileSync(scriptPath, 'utf8'), /\r/);

    const pkgCheck = run([
      posix(path.join(source, 'scripts/check-desktop-packages.sh')),
      '--manifest', posix(path.join(source, 'packages/i18n-ja.pkglist')),
    ]);
    assert.equal(pkgCheck.status, 0, pkgCheck.stderr);
    assert.match(pkgCheck.stdout, /contains 7 packages/);
  });

  check('presets and read-only status work without mutating XDG_CONFIG_HOME', () => {
    const cfg = path.join(temp, 'readonly-cfg');
    const p = run([script, 'presets'], { XDG_CONFIG_HOME: posix(cfg) });
    assert.equal(p.status, 0, p.stderr);
    assert.match(p.stdout, /ru-en-ja\s+ru_RU\.UTF-8\s+us,ru\s+grp:alt_shift_toggle\s+im=fcitx5/);

    const s = run([script, 'status'], { XDG_CONFIG_HOME: posix(cfg) });
    assert.equal(s.status, 0, s.stderr);
    assert.match(s.stdout, /kb_layout=us,ru/);
    assert.match(s.stdout, /im=none/);
    assert.equal(fs.existsSync(cfg), false);
  });

  check('preset ru-en-ja bootstraps wayfire.ini, enables fcitx5 autostart, and writes locale.env', () => {
    const cfg = path.join(temp, 'ja-cfg');
    const r = run([script, 'set', '--preset', 'ru-en-ja'], {
      XDG_CONFIG_HOME: posix(cfg),
      WAYFIRE_CONFIG_FILE: posix(systemWf),
    });
    assert.equal(r.status, 0, r.stderr);
    const envFile = fs.readFileSync(path.join(cfg, 'amede/locale.env'), 'utf8');
    assert.match(envFile, /^AMEOS_LANG=ru_RU\.UTF-8$/m);
    assert.match(envFile, /^AMEOS_IM=fcitx5$/m);

    const wf = fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8');
    assert.match(wf, /^kb_layout = us,ru$/m);
    assert.match(wf, /^kb_options = grp:alt_shift_toggle$/m);
    assert.match(wf, /^fcitx5 = fcitx5 -d$/m);
    assert.match(wf, /^amede = amede$/m);
    // System default must remain untouched
    assert.equal(fs.readFileSync(systemWf, 'utf8'), sysBase);

    // Switching back to en removes fcitx5 autostart while preserving amede = amede
    const r2 = run([script, 'set', '--preset', 'en'], {
      XDG_CONFIG_HOME: posix(cfg),
      WAYFIRE_CONFIG_FILE: posix(systemWf),
    });
    assert.equal(r2.status, 0, r2.stderr);
    const wf2 = fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8');
    assert.match(wf2, /^kb_layout = us$/m);
    assert.match(wf2, /^kb_options =$/m);
    assert.doesNotMatch(wf2, /fcitx5 =/);
    assert.match(wf2, /^amede = amede$/m);

    // Even when WAYFIRE_CONFIG_FILE still exports the system default, status and
    // incremental `set --im fcitx5` must read the user's wayfire.ini (keeping `us`).
    const st = run([script, 'status'], {
      XDG_CONFIG_HOME: posix(cfg),
      WAYFIRE_CONFIG_FILE: posix(systemWf),
    });
    assert.equal(st.status, 0, st.stderr);
    assert.match(st.stdout, /^kb_layout=us$/m);
    const r3 = run([script, 'set', '--im', 'fcitx5'], {
      XDG_CONFIG_HOME: posix(cfg),
      WAYFIRE_CONFIG_FILE: posix(systemWf),
    });
    assert.equal(r3.status, 0, r3.stderr);
    const wf3 = fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8');
    assert.match(wf3, /^kb_layout = us$/m);
    assert.match(wf3, /^fcitx5 = fcitx5 -d$/m);

    // Malformed trailing line in locale.env must be ignored without aborting under set -e
    fs.writeFileSync(path.join(cfg, 'amede/locale.env'), 'AMEOS_LANG=en_US.UTF-8\nAMEOS_IM=broken\n');
    const stBad = run([script, 'status'], { XDG_CONFIG_HOME: posix(cfg) });
    assert.equal(stBad.status, 0, stBad.stderr);
    assert.match(stBad.stdout, /^im=none$/m);
  });

  check('preserves user Wayfire sections, inline comments, and updates duplicate keys idempotently', () => {
    const cfg = path.join(temp, 'custom-cfg');
    const wfPath = path.join(cfg, 'wayfire/wayfire.ini');
    fs.mkdirSync(path.dirname(wfPath), { recursive: true });
    const initial = '# custom\n[input] # keyboard\nkb_layout = us  # first\nkb_layout = de\n' +
      'kb_repeat_rate = 40\n\n[output:DP-1]\nmode = auto\n';
    fs.writeFileSync(wfPath, initial);

    const r1 = run([script, 'set', '--lang', 'ja_JP.UTF-8', '--layout', 'jp,us', '--toggle', 'grp:win_space_toggle', '--im', 'fcitx5'], {
      XDG_CONFIG_HOME: posix(cfg),
    });
    assert.equal(r1.status, 0, r1.stderr);
    const once = fs.readFileSync(wfPath, 'utf8');
    assert.match(once, /^# custom$/m);
    assert.match(once, /^\[input\] # keyboard$/m);
    assert.match(once, /^kb_layout = jp,us  # first$/m);
    assert.match(once, /^kb_layout = jp,us$/m);
    assert.doesNotMatch(once, /kb_layout = de/);
    assert.match(once, /^kb_options = grp:win_space_toggle$/m);
    assert.match(once, /^\[output:DP-1\]$/m);
    assert.match(once, /^\[autostart\]\nfcitx5 = fcitx5 -d$/m);

    const r2 = run([script, 'set', '--lang', 'ja_JP.UTF-8', '--layout', 'jp,us', '--toggle', 'grp:win_space_toggle', '--im', 'fcitx5'], {
      XDG_CONFIG_HOME: posix(cfg),
    });
    assert.equal(r2.status, 0, r2.stderr);
    assert.equal(fs.readFileSync(wfPath, 'utf8'), once);
  });

  check('amede-session exports LANG and fcitx5 env vars from locale.env without eval', () => {
    const cfg = path.join(temp, 'session-cfg');
    const bin = path.join(temp, 'session-bin');
    const runtime = path.join(temp, 'session-rt');
    const outEnv = path.join(temp, 'session-env.txt');
    const marker = path.join(temp, 'pwned');
    fs.mkdirSync(bin, { recursive: true });
    fs.mkdirSync(path.join(cfg, 'amede'), { recursive: true });
    fs.writeFileSync(path.join(cfg, 'amede/locale.env'),
      `AMEOS_LANG=ja_JP.UTF-8\nAMEOS_IM=fcitx5\nAMEOS_LANG=$(touch "${posix(marker)}")\n`);

    const fakeWf = path.join(bin, 'wayfire');
    fs.writeFileSync(fakeWf, `#!/bin/sh\nprintf 'LANG=%s\\nGTK=%s\\nXMOD=%s\\n' "$LANG" "\${GTK_IM_MODULE:-}" "\${XMODIFIERS:-}" > "${posix(outEnv)}"\nexit 0\n`);
    fs.chmodSync(fakeWf, 0o755);
    const fakeFcitx = path.join(bin, 'fcitx5');
    fs.writeFileSync(fakeFcitx, '#!/bin/sh\nexit 0\n');
    fs.chmodSync(fakeFcitx, 0o755);

    const r = run([posix(path.join(source, 'overlay/usr/local/bin/amede-session'))], {
      HOME: posix(temp),
      XDG_CONFIG_HOME: posix(cfg),
      XDG_RUNTIME_DIR: posix(runtime),
      WAYFIRE_CONFIG_FILE: posix(systemWf),
      PATH: `${posix(bin)}:/usr/bin:/bin`,
    });
    assert.equal(r.status, 0, r.stderr);
    assert.equal(fs.existsSync(marker), false, 'locale.env must never be evaled');
    const captured = fs.readFileSync(outEnv, 'utf8');
    assert.match(captured, /^LANG=ja_JP\.UTF-8$/m);
    assert.match(captured, /^GTK=fcitx$/m);
    assert.match(captured, /^XMOD=@im=fcitx$/m);
  });

  check('rejects invalid locales, layouts, toggles, IM values, and injection attempts', () => {
    const cfg = path.join(temp, 'bad-cfg');
    for (const args of [
      ['set'],
      ['set', '--preset', 'invalid'],
      ['set', '--lang', 'ru_RU.UTF-8;id'],
      ['set', '--lang', 'C'],
      ['set', '--layout', 'us,,ru'],
      ['set', '--layout', 'us;rm -rf /'],
      ['set', '--toggle', 'grp:alt\nevil=1'],
      ['set', '--im', 'ibus'],
      ['status', '--preset', 'ru-en'],
    ]) {
      const r = run([script, ...args], { XDG_CONFIG_HOME: posix(cfg) });
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
      assert.match(r.stderr, /ame-locale:/);
    }
    assert.equal(fs.existsSync(cfg), false);
  });

  console.log(`\n${passed} ame-locale checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-locale-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
