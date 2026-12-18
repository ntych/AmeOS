// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/ame-theme and overlay parity.
// Runs on any POSIX host (or Windows with Git Bash); no FreeBSD required.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-theme-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
let passed = 0;

const scriptPath = path.join(source, 'scripts/ame-theme');
const overlayPath = path.join(source, 'overlay/usr/local/bin/ame-theme');
const script = posix(scriptPath);
const themes = path.join(source, 'themes');
const system = path.join(temp, 'system default/wayfire-amede.ini');
const base = '# System defaults\n[core]\nplugins = autostart move resize\n\n[input]\nkb_layout = us\n';
const config = path.join(temp, 'user config');

function run(args, env = {}) {
  const fullEnv = {
    ...process.env,
    XDG_CONFIG_HOME: posix(config),
    AMEOS_THEMES_DIR: posix(themes),
    AMEOS_WAYFIRE_DEFAULT: posix(system),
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

function invoke(args, env = {}) {
  const r = run([script, ...args], env);
  assert.equal(r.status, 0, r.stderr);
  return r.stdout;
}

function write(file, content) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, content);
}

function read(file) {
  return fs.readFileSync(file, 'utf8');
}

function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok ${passed} - ${name}`);
}

const sakura = {
  id: 'sakura', name: 'Sakura', alpha: '0.94', bg: '1d1122', fg: 'fff3f7',
  cursor: '1d1122 ffb1c8', selectionFg: 'fff5f8', selectionBg: '572f4d',
  regular: '2c1a33 ff6b8b 94e2b8 ffd099 c39eff ff9ec4 8ad9e0 f5e3ec',
  bright: '70546c ff94ac b4f2cf ffe3ba d8bdff ffb8d4 ade8ed ffffff',
  background: '0.129 0.075 0.157 1.000', active: '1.000 0.694 0.784 1.000',
  inactive: '0.302 0.173 0.282 1.000', border: 2,
};
const oled = {
  id: 'oled', name: 'OLED', alpha: '1.00', bg: '000000', fg: 'e8edf5',
  cursor: '000000 c5cfdd', selectionFg: 'ffffff', selectionBg: '232938',
  regular: '10131a f2748b 7fd4a8 ebd08d 8faee8 c5a3e8 7bc7d4 d4dce8',
  bright: '4c5363 ff94a8 a2e6c2 f5e0ad aec7f5 d8bff2 9ddce6 ffffff',
  background: '0.000 0.000 0.000 1.000', active: '0.773 0.812 0.867 1.000',
  inactive: '0.102 0.122 0.169 1.000', border: 1,
};

function decoration(t) {
  return `active_color = ${t.active}\ninactive_color = ${t.inactive}\nborder_size = ${t.border}\n`;
}

function checkSynced(dir, t) {
  const header = '# Generated automatically by AmeOS theme sync — do not edit manually.\n' +
    `# Theme: ${t.name} (${t.id})\n\n`;
  const palette = key => t[key].split(' ').map((hex, i) => `${key}${i}=${hex}\n`).join('');
  const include = path.join(dir, 'foot/ameos-theme.ini');
  assert.equal(read(path.join(dir, 'amede/theme')), `${t.name}\n`);
  assert.equal(read(include), header +
    '[main]\nfont=DejaVu Sans Mono:size=11\ninitial-color-theme=dark\n\n[colors-dark]\n' +
    `alpha=${t.alpha}\nbackground=${t.bg}\nforeground=${t.fg}\ncursor=${t.cursor}\n` +
    `selection-foreground=${t.selectionFg}\nselection-background=${t.selectionBg}\n` +
    palette('regular') + palette('bright'));
  assert.equal(read(path.join(dir, 'foot/foot.ini')), '# AmeOS default foot configuration.\n' +
    '# Customize freely; keep the include line for automatic AmeDE theme sync.\n\n' +
    `[main]\ninclude=${posix(include)}\n`);
  assert.equal(read(path.join(dir, 'wayfire/ameos-theme.ini')), header +
    `[core]\nbackground_color = ${t.background}\n\n[decoration]\n` + decoration(t));
  assert.equal(read(path.join(dir, 'wayfire/wayfire.ini')),
    base.replace('\n\n[input]', `\nbackground_color = ${t.background}\n\n[input]`) +
    '\n[decoration]\n' + decoration(t));
  assert.equal(read(system), base);
  assert.deepEqual(fs.readdirSync(path.join(dir, 'foot')).sort(), ['ameos-theme.ini', 'foot.ini']);
  assert.deepEqual(fs.readdirSync(path.join(dir, 'wayfire')).sort(), ['ameos-theme.ini', 'wayfire.ini']);
}

try {
  write(system, base);

  check('POSIX shell syntax is valid and overlay copy matches scripts/ame-theme', () => {
    const r = run(['-n', script]);
    assert.equal(r.status, 0, r.stderr);
    assert.equal(Buffer.compare(fs.readFileSync(scriptPath), fs.readFileSync(overlayPath)), 0,
      'overlay/usr/local/bin/ame-theme drifted from scripts/ame-theme');
    for (const file of [scriptPath, overlayPath, fileURLToPath(import.meta.url)]) {
      assert.doesNotMatch(read(file), /\r/, `expected LF in ${file}`);
    }
  });

  check('overlay contains exactly the canonical theme files, byte for byte', () => {
    const installed = path.join(source, 'overlay/usr/local/share/ameos/themes');
    const files = dir => fs.readdirSync(dir).filter(f => f.endsWith('.theme')).sort();
    assert.deepEqual(files(installed), files(themes));
    for (const file of files(themes)) {
      assert.equal(Buffer.compare(fs.readFileSync(path.join(themes, file)),
        fs.readFileSync(path.join(installed, file))), 0, `overlay drift: ${file}`);
    }
  });

  check('help, default current, sorted list and show are read-only', () => {
    assert.match(invoke(['--help']), /Usage:/);
    assert.match(invoke(['set', '-h']), /--themes-dir/);
    assert.equal(invoke([]), 'amaterasu (Amaterasu)\n');
    assert.equal(invoke(['current']), 'amaterasu (Amaterasu)\n');
    assert.equal(invoke(['list']), '* amaterasu (Amaterasu)\n  oled (OLED)\n  sakura (Sakura)\n');
    assert.equal(invoke(['show', 'SaKuRa']), 'id=sakura\nname=Sakura\noled_protection=false\n' +
      'bg=#211328\nsurface=#211326e0\nfg=#fff5f8\naccent=#ffb1c8\nterm_bg=#1d1122\n' +
      'term_fg=#fff3f7\nterm_alpha=0.94\nwf_active_color=#ffb1c8ff\nwf_border_size=2\n');
    assert.match(invoke(['show']), /^id=amaterasu\n/);
    assert.equal(fs.existsSync(config), false);
  });

  check('set Sakura honors both overrides, bootstraps configs and protects the system default', () => {
    invoke(['--themes-dir', posix(themes), 'set', 'sakura', '--wayfire-default', posix(system)], {
      AMEOS_THEMES_DIR: posix(path.join(temp, 'missing')),
      AMEOS_WAYFIRE_DEFAULT: posix(path.join(temp, 'missing.ini')),
      WAYFIRE_CONFIG_FILE: posix(system),
    });
    checkSynced(config, sakura);
    assert.equal(invoke(['current']), 'sakura (Sakura)\n');
    assert.match(invoke(['list']), /^\* sakura \(Sakura\)$/m);
  });

  check('mixed-case shorthand selects OLED and sync restores missing files from the saved name', () => {
    invoke(['oLeD']);
    checkSynced(config, oled);
    assert.equal(invoke([]), 'oled (OLED)\n');
    assert.match(invoke(['show']), /^id=oled\nname=OLED\noled_protection=true\n/);
    for (const file of ['foot/ameos-theme.ini', 'foot/foot.ini', 'wayfire/ameos-theme.ini', 'wayfire/wayfire.ini']) {
      fs.unlinkSync(path.join(config, file));
    }
    invoke(['sync']);
    checkSynced(config, oled);
  });

  check('sync defaults to Amaterasu and ignores invalid saved names', () => {
    const dir = path.join(temp, 'fallback');
    const env = { XDG_CONFIG_HOME: posix(dir), AMEOS_WAYFIRE_DEFAULT: posix(path.join(temp, 'absent')) };
    invoke(['sync'], env);
    assert.match(read(path.join(dir, 'foot/ameos-theme.ini')), /\nbackground=120f22\n/);
    assert.match(read(path.join(dir, 'wayfire/ameos-theme.ini')), /background_color = 0.063 0.059 0.137 1.000/);
    assert.equal(fs.existsSync(path.join(dir, 'wayfire/wayfire.ini')), false);
    for (const bad of ['unknown', '../sakura', 'OLED\nSakura']) {
      write(path.join(dir, 'amede/theme'), `${bad}\n`);
      assert.equal(invoke(['current'], env), 'amaterasu (Amaterasu)\n');
    }
  });

  check('never creates a foot include or changes the selection if palette creation fails', () => {
    const dir = path.join(temp, 'blocked');
    write(path.join(dir, 'amede/theme'), 'OLED\n');
    fs.mkdirSync(path.join(dir, 'foot/ameos-theme.ini'), { recursive: true });
    const r = run([script, 'set', 'sakura'], { XDG_CONFIG_HOME: posix(dir) });
    assert.notEqual(r.status, 0);
    assert.deepEqual(fs.readdirSync(path.join(dir, 'foot')), ['ameos-theme.ini']);
    assert.equal(read(path.join(dir, 'amede/theme')), 'OLED\n');
    assert.equal(fs.existsSync(path.join(dir, 'wayfire/ameos-theme.ini')), false);
  });

  if (process.platform !== 'win32') {
    check('skips the foot bootstrap when its include path contains a newline', () => {
      const dir = path.join(temp, 'line\nbreak');
      invoke(['oled'], { XDG_CONFIG_HOME: posix(dir) });
      assert.equal(fs.existsSync(path.join(dir, 'foot/foot.ini')), false);
      assert.match(read(path.join(dir, 'foot/ameos-theme.ini')), /# Theme: OLED/);
    });
  }

  check('preserves foot.ini and updates only the four Wayfire keys, idempotently', () => {
    const dir = path.join(temp, 'custom');
    const env = { XDG_CONFIG_HOME: posix(dir) };
    const foot = path.join(dir, 'foot/foot.ini');
    const wayfire = path.join(dir, 'wayfire/wayfire.ini');
    const custom = '# user foot.ini\n[main]\nfont=My Font:size=15\n';
    const before = '# User config\n[core]\nplugins = move resize\n  background_color=old  # keep\n' +
      'background_color = second\n\n[input] # keyboard\nkb_layout = us,ru\n\n[output:DP-1]\nmode = auto\n' +
      'border_size = 99\n\n[decoration]\ntitle_height = 24\n; active_color = commented\n' +
      'active_color = old\ninactive_color=old\nborder_size = 9\n\n[autostart]\namede = amede\n\n';
    const expected = before.replace('  background_color=old', `background_color = ${sakura.background}`)
      .replace('background_color = second', `background_color = ${sakura.background}`)
      .replace('active_color = old\ninactive_color=old\nborder_size = 9\n', decoration(sakura));
    write(foot, custom);
    write(wayfire, before);
    for (const args of [['set', 'Sakura'], ['sync'], ['sakura']]) {
      invoke(args, env);
      assert.equal(read(foot), custom);
      assert.equal(read(wayfire), expected);
    }
  });

  check('honors explicit Wayfire config, then wayfire.ini, then wayfire-amede.ini', () => {
    const dir = path.join(temp, 'priority');
    const env = { XDG_CONFIG_HOME: posix(dir) };
    const explicit = path.join(temp, 'custom wayfire.ini');
    const primary = path.join(dir, 'wayfire/wayfire.ini');
    const alternate = path.join(dir, 'wayfire/wayfire-amede.ini');
    const before = '[decoration]\ntitle_height = 24\n\n \n[other]\nx = 1\n';
    const expected = '[decoration]\ntitle_height = 24\n' + decoration(oled) +
      `\n \n[other]\nx = 1\n\n[core]\nbackground_color = ${oled.background}\n`;
    for (const file of [explicit, primary, alternate]) write(file, before);
    invoke(['oled'], { ...env, WAYFIRE_CONFIG_FILE: posix(explicit) });
    assert.equal(read(explicit), expected);
    assert.equal(read(primary), before);
    invoke(['sync'], { ...env, WAYFIRE_CONFIG_FILE: posix(system) });
    assert.equal(read(system), base);
    assert.equal(read(primary), expected);
    assert.equal(read(alternate), before);
    fs.unlinkSync(primary);
    invoke(['sync'], env);
    assert.equal(read(alternate), expected);
    assert.equal(fs.existsSync(primary), false);
  });

  if (process.platform !== 'win32' && process.getuid() !== 0) {
    check('warns and skips read-only or symlinked Wayfire configs and preserves mode', () => {
      const dir = path.join(temp, 'read-only');
      const file = path.join(dir, 'session.ini');
      write(file, base);
      fs.chmodSync(file, 0o444);
      const r = run([script, 'oled'], { XDG_CONFIG_HOME: posix(dir), WAYFIRE_CONFIG_FILE: posix(file) });
      assert.equal(r.status, 0, r.stderr);
      assert.match(r.stderr, /warning:.*Wayfire/);
      assert.equal(read(file), base);
      assert.equal(read(path.join(dir, 'amede/theme')), 'OLED\n');

      const privDir = path.join(temp, 'private-wf');
      const privWf = path.join(privDir, 'wayfire/wayfire.ini');
      write(privWf, base);
      fs.chmodSync(privWf, 0o600);
      invoke(['sakura'], { XDG_CONFIG_HOME: posix(privDir) });
      assert.equal(fs.statSync(privWf).mode & 0o777, 0o600);

      const symDir = path.join(temp, 'symlink-wf');
      const dotfiles = path.join(temp, 'dotfiles-wayfire.ini');
      const symWf = path.join(symDir, 'wayfire/wayfire.ini');
      write(dotfiles, base);
      fs.mkdirSync(path.dirname(symWf), { recursive: true });
      fs.symlinkSync(dotfiles, symWf);
      const rs = run([script, 'oled'], { XDG_CONFIG_HOME: posix(symDir) });
      assert.equal(rs.status, 0, rs.stderr);
      assert.match(rs.stderr, /symlinked Wayfire/);
      assert.equal(fs.lstatSync(symWf).isSymbolicLink(), true);
      assert.equal(read(dotfiles), base);
    });
  }

  check('accepts display names, literal equals, uppercase RGB, RGBA and rejects unsupported custom IDs', () => {
    const dir = path.join(temp, 'extra');
    const customThemes = path.join(temp, 'themes');
    const env = { XDG_CONFIG_HOME: posix(dir), AMEOS_THEMES_DIR: posix(customThemes) };
    const spec = read(path.join(themes, 'sakura.theme'))
      .replace('name=Sakura', 'name=Sakura Blossom').replace('DejaVu Sans Mono', 'Test=Mono')
      .replace('term_bg=#1d1122', 'term_bg=#A0b1C2').replace('wf_bg_color=#211328ff', 'wf_bg_color=#010280')
      .replace('wf_active_color=#ffb1c8ff', 'wf_active_color=#Ff000080').trimEnd();
    write(path.join(customThemes, 'sakura.theme'), spec);
    write(path.join(customThemes, 'rose_2.theme'), spec.replace('id=sakura', 'id=rose_2')
      .replace('name=Sakura Blossom', 'name=Rose Garden'));

    // Unsupported custom theme IDs must be rejected before modifying configs.
    for (const bad of [['set', 'rose_2'], ['set', 'Rose Garden'], ['rose_2']]) {
      const r = run([script, ...bad], env);
      assert.notEqual(r.status, 0);
      assert.equal(fs.existsSync(dir), false);
    }

    invoke(['set', 'SAKURA blossom'], env);
    assert.equal(invoke(['current'], env), 'sakura (Sakura Blossom)\n');
    assert.match(invoke(['show', 'SAKURA'], env), /^id=sakura\n/);
    const foot = read(path.join(dir, 'foot/ameos-theme.ini'));
    assert.match(foot, /\nfont=Test=Mono:size=11\n/);
    assert.match(foot, /\nbackground=a0b1c2\n/);
    const fragment = read(path.join(dir, 'wayfire/ameos-theme.ini'));
    assert.match(fragment, /\nbackground_color = 0.004 0.008 0.502 1.000\n/);
    assert.match(fragment, /\nactive_color = 1.000 0.000 0.000 0.502\n/);
    assert.equal(invoke(['list'], env), '* sakura (Sakura Blossom)\n');
  });

  check('rejects unknown themes, traversal, missing values and extra arguments', () => {
    const dir = path.join(temp, 'bad-args');
    for (const args of [
      ['set', 'missing'], ['missing'], ['set', '../etc/passwd'], ['show', '../sakura'],
      ['set'], ['--themes-dir'], ['set', 'oled', '--wayfire-default'], ['--unknown'],
      ['sync', 'oled'], ['current', 'sakura'], ['show', 'oled', 'extra'],
    ]) {
      const r = run([script, ...args], { XDG_CONFIG_HOME: posix(dir) });
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
      assert.match(r.stderr, /ame-theme:/);
    }
    assert.equal(fs.existsSync(dir), false);
  });

  check('rejects malformed or injected tokens before writing any configs', () => {
    const dir = path.join(temp, 'bad-config');
    const badThemes = path.join(temp, 'bad-themes');
    const env = { XDG_CONFIG_HOME: posix(dir), AMEOS_THEMES_DIR: posix(badThemes) };
    const original = read(path.join(themes, 'sakura.theme'));
    const marker = path.join(temp, 'executed');
    for (const [key, value] of [
      ['id', '../sakura'], ['name', ''], ['name', 'Bad\tName'], ['oled_protection', 'yes'],
      ['bg', '#gg1122'], ['surface_alt', '#1122334'], ['term_regular7', '#12345'],
      ['term_fg', '#123456\n[main]\ninclude=evil'], ['term_alpha', '0.9.4'],
      ['term_alpha', '.9'], ['term_alpha', '2.00'], ['term_alpha', '1.01'],
      ['font_mono', 'Mono\r[main]'], ['font_mono', 'Mo\0no'],
      ['font_size_mono', '-1'], ['wf_border_size', '1.5'], ['wf_active_color', '#1234567z'],
      ['wf_inactive_color', `$(touch "${posix(marker)}")`], ['term_bright7', null],
    ]) {
      const spec = original.replace(new RegExp(`^${key}=.*$`, 'm'), value === null ? '' : `${key}=${value}`);
      assert.notEqual(spec, original);
      write(path.join(badThemes, 'sakura.theme'), spec);
      const r = run([script, 'set', 'sakura'], env);
      assert.notEqual(r.status, 0, `accepted invalid ${key}: ${value}`);
      assert.match(r.stderr, /ame-theme:/);
      assert.equal(fs.existsSync(dir), false);
      assert.equal(fs.existsSync(marker), false);
    }
  });

  console.log(`\n${passed} ame-theme checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-theme-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
