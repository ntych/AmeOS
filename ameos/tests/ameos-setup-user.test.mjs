// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/ameos-setup-user and overlay parity.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-setup-user-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

const scriptPath = path.join(source, 'scripts/ameos-setup-user');
const overlayPath = path.join(source, 'overlay/usr/local/bin/ameos-setup-user');
const script = posix(scriptPath);
const sysWf = path.join(temp, 'sys/wayfire-amede.ini');

function run(args, env = {}) {
  const fullEnv = {
    ...process.env,
    AMEOS_THEMES_DIR: posix(path.join(source, 'themes')),
    AMEOS_WAYFIRE_DEFAULT: posix(sysWf),
    WAYFIRE_CONFIG_FILE: '',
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
  fs.writeFileSync(sysWf,
    '[core]\nplugins = autostart move resize decoration\n\n' +
    '[input]\nkb_layout = us,ru\nkb_options = grp:alt_shift_toggle\n\n' +
    '[autostart]\namede = amede\n');

  check('POSIX syntax, LF endings, and overlay parity for ameos-setup-user', () => {
    const r = run(['-n', script]);
    assert.equal(r.status, 0, r.stderr);
    assert.equal(Buffer.compare(fs.readFileSync(scriptPath), fs.readFileSync(overlayPath)), 0,
      'overlay/usr/local/bin/ameos-setup-user drifted from scripts/ameos-setup-user');
    assert.doesNotMatch(fs.readFileSync(scriptPath, 'utf8'), /\r/);
  });

  check('--dry-run prints plan and writes no user files', () => {
    const cfg = path.join(temp, 'dry-cfg');
    const r = run([script, '--non-interactive', '--dry-run', '--theme', 'sakura', '--preset', 'ru-en-ja'], {
      XDG_CONFIG_HOME: posix(cfg),
      AMEOS_CURRENT_USER: 'alice',
      AMEOS_CURRENT_UID: '1000',
    });
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /dry-run mode/);
    assert.match(r.stdout, /would run: .*ame-theme set sakura/);
    assert.match(r.stdout, /would run: .*ame-locale set --preset ru-en-ja/);
    assert.equal(fs.existsSync(cfg), false);
  });

  check('end-to-end non-interactive setup configures target user HOME, theme, locale, video group, and passcode', () => {
    const targetHome = path.join(temp, 'alice-home');
    const cfg = path.join(targetHome, '.config');
    const rootCfg = path.join(temp, 'root-config');
    const bin = path.join(temp, 'mock-bin');
    const pwLog = path.join(temp, 'pw.log');
    const passLog = path.join(temp, 'pass.log');
    fs.mkdirSync(bin, { recursive: true });
    fs.mkdirSync(targetHome, { recursive: true });

    const fakePw = path.join(bin, 'pw');
    fs.writeFileSync(fakePw, `#!/bin/sh
if [ "$1" = usershow ]; then
  printf 'alice:*:1001:1001::0:0:Alice:${posix(targetHome)}:/bin/sh\\n'
  exit 0
fi
printf '%s\\n' "$*" >> "${posix(pwLog)}"
exit 0
`);
    fs.chmodSync(fakePw, 0o755);

    const fakeId = path.join(bin, 'id');
    fs.writeFileSync(fakeId, '#!/bin/sh\ncase "$1" in -un) echo alice;; -u) echo 0;; -Gn) echo "alice wheel";; esac\n');
    fs.chmodSync(fakeId, 0o755);

    const fakeAmede = path.join(bin, 'amede');
    fs.writeFileSync(fakeAmede, `#!/bin/sh\nprintf '%s|HOME=%s|XDG=%s\\n' "$*" "$HOME" "$XDG_CONFIG_HOME" >> "${posix(passLog)}"\nexit 0\n`);
    fs.chmodSync(fakeAmede, 0o755);

    const fakeRunAs = path.join(bin, 'runas');
    fs.writeFileSync(fakeRunAs, '#!/bin/sh\nshift\nexec "$@"\n');
    fs.chmodSync(fakeRunAs, 0o755);

    const r = run([
      script, '--non-interactive', '--user', 'alice', '--theme', 'oled',
      '--preset', 'ru-en-ja', '--set-passcode',
    ], {
      HOME: posix(path.join(temp, 'root-home')),
      XDG_CONFIG_HOME: posix(rootCfg),
      PATH: `${posix(bin)}:/mingw64/bin:/usr/bin:/bin`,
      AMEOS_CURRENT_USER: 'root',
      AMEOS_CURRENT_UID: '0',
      AMEOS_RUN_AS_USER: posix(fakeRunAs),
      AMEOS_AMEDE_BIN: posix(fakeAmede),
    });
    assert.equal(r.status, 0, r.stderr);
    assert.equal(fs.readFileSync(pwLog, 'utf8').trim(), 'groupmod video -m alice');
    assert.equal(
      fs.readFileSync(passLog, 'utf8').trim(),
      `--set-passcode|HOME=${posix(targetHome)}|XDG=${posix(cfg)}`,
    );
    assert.equal(fs.existsSync(rootCfg), false, 'root XDG_CONFIG_HOME must not be modified');
    assert.equal(fs.readFileSync(path.join(cfg, 'amede/theme'), 'utf8'), 'OLED\n');
    assert.match(fs.readFileSync(path.join(cfg, 'amede/locale.env'), 'utf8'), /^AMEOS_IM=fcitx5$/m);
    const wf = fs.readFileSync(path.join(cfg, 'wayfire/wayfire.ini'), 'utf8');
    assert.match(wf, /^background_color = 0\.000 0\.000 0\.000 1\.000$/m);
    assert.match(wf, /^fcitx5 = fcitx5 -d$/m);
    assert.match(r.stdout, /video_group=added/);
  });

  check('--non-interactive --set-passcode rejects TTY stdin before making changes', () => {
    const cfg = path.join(temp, 'tty-cfg');
    const r = run([script, '--non-interactive', '--set-passcode', '--theme', 'sakura'], {
      XDG_CONFIG_HOME: posix(cfg),
      AMEOS_CURRENT_USER: 'alice',
      AMEOS_CURRENT_UID: '1000',
      AMEOS_ASSUME_TTY: 'yes',
    });
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /requires piping the passcode on stdin/);
    assert.equal(fs.existsSync(cfg), false);
  });

  check('--require-video-group fails cleanly when non-root lacks video group', () => {
    const cfg = path.join(temp, 'novid-cfg');
    const bin = path.join(temp, 'novid-bin');
    fs.mkdirSync(bin, { recursive: true });
    const fakeId = path.join(bin, 'id');
    fs.writeFileSync(fakeId, '#!/bin/sh\ncase "$1" in -un) echo bob;; -u) echo 1001;; -Gn) echo "bob staff";; esac\n');
    fs.chmodSync(fakeId, 0o755);

    const r = run([script, '--non-interactive', '--require-video-group', '--theme', 'amaterasu'], {
      XDG_CONFIG_HOME: posix(cfg),
      PATH: `${posix(bin)}:/mingw64/bin:/usr/bin:/bin`,
      AMEOS_CURRENT_USER: 'bob',
      AMEOS_CURRENT_UID: '1001',
    });
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /cannot add bob to group video/);
    assert.equal(fs.existsSync(cfg), false);
  });

  check('rejects invalid usernames, themes, presets, and conflicting flags', () => {
    for (const args of [
      ['--non-interactive', '--user', '../root'],
      ['--non-interactive', '--user', '-alice'],
      ['--non-interactive', '--theme', 'unknown'],
      ['--non-interactive', '--preset', 'bad'],
      ['--non-interactive', '--skip-video-group', '--require-video-group'],
      ['--unknown-flag'],
    ]) {
      const r = run([script, ...args], {
        XDG_CONFIG_HOME: posix(path.join(temp, 'bad-cfg')),
        AMEOS_CURRENT_USER: 'alice',
        AMEOS_CURRENT_UID: '1000',
      });
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
      assert.match(r.stderr, /ameos-setup-user:/);
    }
  });

  console.log(`\n${passed} ameos-setup-user checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-setup-user-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
