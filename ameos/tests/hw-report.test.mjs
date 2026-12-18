// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/ameos-hw-report and its installed copy.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-hw-report-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
const scriptPath = path.join(source, 'scripts/ameos-hw-report');
const overlayPath = path.join(source, 'overlay/usr/local/bin/ameos-hw-report');
const script = posix(scriptPath);
const bin = path.join(temp, 'mock bin');
const base = path.join(temp, 'base');
const files = {
  AMEOS_OS_RELEASE: posix(path.join(temp, 'os-release')),
  AMEOS_DRI_DIR: posix(path.join(temp, 'dri')),
  AMEOS_SNDSTAT: posix(path.join(temp, 'sndstat')),
  AMEOS_SEATD_SOCK: posix(path.join(temp, 'seatd.sock')),
};
let passed = 0;

function run(args, env = {}) {
  // The Git for Windows launcher prepends its own uname and id to PATH.
  // Set PATH after launch and run the collector in that same shell.
  const fullEnv = { ...process.env, ...files, PROBE_PATH: `${posix(bin)}:${posix(base)}`, ...env };
  if (process.platform === 'win32') fullEnv.PATH = '/mingw64/bin:/usr/bin:/bin';
  const command = args[0] === '-n' ? args : ['-c', 'export PATH="$PROBE_PATH"; . "$0"', ...args];
  const result = spawnSync(shell, command, {
    cwd: temp, encoding: 'utf8', timeout: 15000, env: fullEnv,
  });
  if (result.error) throw result.error;
  assert.equal(result.signal, null, `process interrupted: ${result.stderr}`);
  return result;
}

function invoke(args = [], env = {}) {
  const r = run([script, ...args], env);
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stderr, '');
  return r.stdout;
}

function mock(name, body, directory = bin) {
  fs.writeFileSync(path.join(directory, name), `#!/bin/sh\nset -eu\n${body}\n`, { mode: 0o755 });
}

function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok ${passed} - ${name}`);
}

const headings = [
  '# AmeOS Hardware Validation Report',
  '## System & Firmware',
  '## Graphics & DRM',
  '## Network',
  '## Audio',
  '## Power & Battery',
  '## Storage & ZFS Boot Environments',
  '## Desktop Stack Readiness',
];
const network = `em0: flags=8863<UP,BROADCAST>
    ether aA:bb:CC:01:02:03
    inet 192.0.2.42 netmask 0xffffff00 broadcast 192.0.2.255
    inet6 fe80::f00d:1234%em0 prefixlen 64
    inet6 2001:DB8:1:2:3:4:5:6789 prefixlen 64
    inet6 ::ffff:198.51.100.15
    inet6 2001:db8::
wlan0:
    ssid HomeNet channel 6 bssid 00:11:22:33:44:55
    ssid "Private Guest Wi-Fi" channel 1
    ssid "Dana"s guest Wi-Fi" channel 36 bssid 66:77:88:99:aa:bb
lo0:
    inet 127.0.0.1
    inet6 ::1 prefixlen 128`;

try {
  fs.mkdirSync(base);
  fs.mkdirSync(bin);
  // Keep the host's FreeBSD probes out of the fallback test, even on FreeBSD.
  for (const name of ['awk', 'cat', 'date', 'ls', 'mktemp', 'mv', 'rm']) {
    mock(name, `PATH=/usr/bin:/bin\nexec ${name} "$@"`, base);
  }

  check('POSIX shell syntax, LF endings and byte-for-byte overlay parity', () => {
    const r = run(['-n', script]);
    assert.equal(r.status, 0, r.stderr);
    assert.deepEqual(fs.readFileSync(scriptPath), fs.readFileSync(overlayPath));
    for (const file of [scriptPath, overlayPath, fileURLToPath(import.meta.url)]) {
      assert.doesNotMatch(fs.readFileSync(file, 'utf8'), /\r/, `expected LF in ${file}`);
    }
  });

  check('--help and -h describe output and privacy options', () => {
    const help = invoke(['--help']);
    assert.match(help, /Usage: ameos-hw-report/);
    assert.match(help, /--output PATH/);
    assert.match(help, /--redact/);
    assert.match(help, /--no-redact/);
    assert.equal(invoke(['-h']), help);
  });

  fs.writeFileSync(path.join(temp, 'os-release'), `PRETTY_NAME="AmeOS Test Edition"
VERSION='15.0-RELEASE'
VARIANT_ID=desktop
IGNORED=private-field
BUILD_ID="$(printf injected)=42"`);
  fs.mkdirSync(path.join(temp, 'dri'));
  for (const name of ['card0', 'renderD128']) fs.writeFileSync(path.join(temp, 'dri', name), '');
  fs.writeFileSync(path.join(temp, 'sndstat'), 'pcm0: <Mock HDA> (play/rec) default\n');
  mock('uname', `[ "$*" = "-a" ] && [ "$LC_ALL" = C ] || exit 1
echo 'FreeBSD testvm 15.0-RELEASE amd64'`);
  mock('sysctl', `[ "$#" -eq 2 ] && [ "$1" = -n ] || exit 1
case "$2" in
  hw.model) echo 'Mock CPU' ;;
  hw.ncpu) echo 8 ;;
  hw.physmem) echo 17179869184 ;;
  machdep.bootmethod) echo UEFI ;;
  hw.acpi.acline) echo 1 ;;
  hw.acpi.battery.life) echo 75 ;;
  hw.acpi.battery.state) echo partial; echo denied >&2; exit 1 ;;
  hw.acpi.battery.time) echo 123 ;;
  *) exit 1 ;;
esac`);
  mock('pciconf', `[ "$*" = -lv ] || exit 1
cat <<'EOF'
hostb0@pci0:0:0:0:
    device = 'Host bridge'
vgapci0@pci0:0:2:0:
    vendor = 'Mock GPU'
    device = 'Integrated graphics'
em0@pci0:0:3:0:
    class = network
none0@pci0:1:0:0:
    device = 'Second GPU'
    class = display
EOF`);
  mock('kldstat', `printf '%s\\n' kernel drm.ko i915kms.ko amdgpu.ko radeonkms.ko nvidia.ko snd_hda.ko`);
  mock('ifconfig', `cat <<'EOF'\n${network}\nEOF`);
  mock('mixer', "echo 'vol 0.80:0.80'");
  mock('zpool', `[ "$*" = "status -x" ] && echo 'all pools are healthy'`);
  mock('bectl', `[ "$*" = list ] && echo 'ameos-default NR / 2G 2026-10-10 14:31'`);
  mock('id', `[ "$*" = -Gn ] && echo "\${MOCK_GROUPS:-wheel video operator}"`);
  for (const name of ['wayfire', 'amede', 'amede-session', 'foot', 'seatd']) mock(name, 'exit 1');

  const report = invoke();
  check('all eight sections include the expected probes and only selected release data', () => {
    assert.deepEqual(report.match(/^#+ .+$/gm), headings);
    assert.match(report, /Generated \(UTC\): \d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ/);
    assert.match(report, /uname -a: FreeBSD testvm 15.0-RELEASE amd64/);
    assert.match(report, /PRETTY_NAME=AmeOS Test Edition\nVERSION=15\.0-RELEASE\nVARIANT_ID=desktop/);
    assert.ok(report.includes('BUILD_ID=$(printf injected)=42'));
    assert.doesNotMatch(report, /private-field|partial|denied/);
    for (const line of [
      'hw.model: Mock CPU', 'hw.ncpu: 8', 'hw.physmem: 17179869184', 'machdep.bootmethod: UEFI',
      'vol 0.80:0.80', 'pcm0: <Mock HDA> (play/rec) default', 'hw.acpi.acline: 1',
      'hw.acpi.battery.life: 75', 'hw.acpi.battery.state: (unavailable)', 'hw.acpi.battery.time: 123',
      'all pools are healthy', 'ameos-default NR / 2G 2026-10-10 14:31',
    ]) assert.ok(report.includes(line), `missing ${line}`);
  });

  check('graphics keeps complete display blocks, DRI entries and graphics modules only', () => {
    assert.match(report, /vgapci0@pci0:0:2:0:\n +vendor = 'Mock GPU'\n +device = 'Integrated graphics'/);
    assert.match(report, /none0@pci0:1:0:0:\n +device = 'Second GPU'\n +class = display/);
    assert.match(report, /card0\nrenderD128/);
    assert.match(report, /drm\.ko\ni915kms\.ko\namdgpu\.ko\nradeonkms\.ko\nnvidia\.ko/);
    assert.doesNotMatch(report, /Host bridge|class = network|kernel|snd_hda/);
  });

  check('default redaction masks identifiers and preserves loopback and interface details', () => {
    assert.match(report, /^Redaction: on$/m);
    assert.doesNotMatch(report, /aA:bb:CC|00:11:22|66:77:88|192\.0\.2|198\.51\.100|fe80:|2001:|HomeNet|Private|Guest Wi-Fi|Dana|guest Wi-Fi/);
    assert.match(report, /ether <redacted-mac>/);
    assert.match(report, /inet <redacted-ipv4> netmask 0xffffff00 broadcast <redacted-ipv4>/);
    assert.equal(report.match(/<redacted-ipv6>/g)?.length, 4);
    assert.match(report, /ssid <redacted> channel 6 bssid <redacted-mac>/);
    assert.match(report, /ssid <redacted> channel 1/);
    assert.match(report, /ssid <redacted> channel 36 bssid <redacted-mac>/);
    assert.match(report, /inet 127\.0\.0\.1\n +inet6 ::1 prefixlen 128/);
  });

  check('--no-redact preserves raw output and --redact re-enables filtering across probes', () => {
    const raw = invoke(['--no-redact']);
    assert.match(raw, /^Redaction: off$/m);
    assert.ok(raw.includes(network));
    fs.writeFileSync(path.join(temp, 'other audio'),
      'device on 203.0.113.8 MAC:10:20:30:40:50:60 firmware 2026.12.18.1\n');
    const again = invoke(['--no-redact', '--redact'], {
      AMEOS_SNDSTAT: posix(path.join(temp, 'other audio')), MOCK_GROUPS: 'wheel videogames',
    });
    assert.ok(again.includes('device on <redacted-ipv4> MAC:<redacted-mac> firmware 2026.12.18.1'));
    assert.doesNotMatch(again, /HomeNet|203\.0\.113\.8/);
    assert.match(again, /video group: no/);
  });

  check('desktop distinguishes installed commands, socket state and exact group membership', () => {
    for (const name of ['wayfire', 'amede', 'amede-session', 'foot', 'seatd']) {
      assert.ok(report.includes(`\n${name}: available\n`));
    }
    for (const name of ['fcitx5', 'ame-loader', 'ame-theme', 'ame-locale', 'ame-be', 'seatd socket']) {
      assert.ok(report.includes(`\n${name}: (unavailable)\n`));
    }
    assert.match(report, /video group: yes/);
  });

  const dir = path.join(temp, 'output dir');
  const dest = path.join(dir, 'report.md');
  fs.mkdirSync(dir);
  check('--output and -o replace the destination without stdout or temporary leftovers', () => {
    fs.writeFileSync(dest, 'previous\n');
    assert.equal(invoke(['--output', posix(dest)]), '');
    const saved = fs.readFileSync(dest, 'utf8');
    assert.deepEqual(saved.match(/^#+ .+$/gm), headings);
    assert.match(saved, /ssid <redacted>/);
    assert.equal(invoke(['-o', 'output dir/report.md', '--no-redact']), '');
    assert.ok(fs.readFileSync(dest, 'utf8').includes(network));
    assert.deepEqual(fs.readdirSync(dir), ['report.md']);
  });

  check('a failed same-directory rename preserves the old report and cleans up', () => {
    fs.writeFileSync(dest, 'previous\n');
    mock('mv', `[ "$1" != -f ] || shift
[ "\${1%/*}" = "\${2%/*}" ] && [ "$1" != "$2" ] || exit 2
[ "$(cat "$2")" = previous ] || exit 3
IFS= read -r title < "$1"
[ "$title" = "# AmeOS Hardware Validation Report" ] || exit 4
exit 73`);
    const r = run([script, '--output', posix(dest)]);
    assert.equal(r.status, 73, r.stderr);
    assert.equal(fs.readFileSync(dest, 'utf8'), 'previous\n');
    assert.deepEqual(fs.readdirSync(dir), ['report.md']);
  });

  check('missing tools and files yield a complete report with unavailable markers', () => {
    const missing = posix(path.join(temp, 'absent'));
    const fallback = invoke([], {
      PROBE_PATH: posix(base), AMEOS_OS_RELEASE: missing, AMEOS_DRI_DIR: missing,
      AMEOS_SNDSTAT: missing, AMEOS_SEATD_SOCK: missing,
    });
    assert.deepEqual(fallback.match(/^#+ .+$/gm), headings);
    for (const label of ['uname -a', '/etc/os-release', 'hw.model', 'pciconf -lv (display devices)',
      '/dev/dri', 'kldstat (graphics modules)', 'ifconfig', 'mixer', '/dev/sndstat',
      'hw.acpi.acline', 'zpool status -x', 'bectl list', 'wayfire', 'video group']) {
      assert.ok(fallback.replaceAll(':\n', ': ').includes(`${label}: (unavailable)`), label);
    }
  });

  check('rejects unknown options and missing output values', () => {
    for (const args of [['--unknown'], ['unexpected'], ['--output'], ['-o'], ['-o', ''], ['--output', '--redact']]) {
      const r = run([script, ...args]);
      assert.notEqual(r.status, 0, JSON.stringify(args));
      assert.match(r.stderr, /ameos-hw-report: (unknown option|missing value)/);
      assert.equal(r.stdout, '');
    }
  });

  console.log(`\n${passed} ameos-hw-report checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-hw-report-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
