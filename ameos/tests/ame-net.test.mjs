// SPDX-License-Identifier: BSD-2-Clause
// Tests for ameos/scripts/ame-net and its installed copy.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-net-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
const scriptPath = path.join(source, 'scripts/ame-net');
const overlayPath = path.join(source, 'overlay/usr/local/bin/ame-net');
const script = posix(scriptPath);
const bin = path.join(temp, 'mock bin');
const etc = path.join(temp, 'mock etc');
const wpa = path.join(etc, 'wpa_supplicant.conf');
const resolv = path.join(etc, 'resolv.conf');
const log = path.join(temp, 'actions.log');
const read = file => fs.readFileSync(file, 'utf8');
let passed = 0;

function run(args, input = '', env = {}) {
  const fullEnv = {
    ...process.env,
    AMEOS_WPA_CONF: posix(wpa),
    AMEOS_RESOLV_CONF: posix(resolv),
    AMEOS_SERVICE_BIN: '',
    AMEOS_SYSRC_BIN: '',
    MOCK_BIN: posix(bin),
    ACTIONS: posix(log),
    IFACES: 'lo0 em0 wlan0 wlan1',
    RC_WPA: 'WPA DHCP',
    ...env,
  };
  // Git for Windows prepends its own utilities at launch. Install the
  // mocks afterwards so even the Windows route.exe cannot take precedence.
  if (process.platform === 'win32') fullEnv.PATH = '/mingw64/bin:/usr/bin:/bin';
  // MSYS splits unquoted CR/LF in Windows command lines. Reconstruct the
  // argument vector from quoted variables so those bytes reach the CLI.
  const params = args.map((arg, i) => {
    fullEnv[`NET_ARG_${i}`] = arg;
    return `"$NET_ARG_${i}"`;
  });
  const command = args[0] === '-n' ? args
    : ['-c', `export PATH="$MOCK_BIN:/usr/bin:/bin"; set -- ${params.join(' ')}; . "$0"`, script];
  const r = spawnSync(shell, command, {
    cwd: temp, encoding: 'utf8', timeout: 15000, env: fullEnv, input,
  });
  if (r.error) throw r.error;
  assert.equal(r.signal, null, `process interrupted: ${r.stderr}`);
  return r;
}

function invoke(...args) {
  const r = run(...args);
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stderr, '');
  return r.stdout;
}

function reject(args, input, env) {
  const r = run(args, input, env);
  assert.notEqual(r.status, 0, JSON.stringify(args));
  assert.match(r.stderr, /ame-net:/);
  assert.equal(r.stdout, '');
  return r.stderr;
}

function mock(name, body) {
  fs.writeFileSync(path.join(bin, name), `#!/bin/sh\nset -eu\n${body}\n`, { mode: 0o755 });
}

function check(name, fn) {
  fs.writeFileSync(log, '');
  fn();
  passed += 1;
  console.log(`ok ${passed} - ${name}`);
}

const pseudo = ['lo0', 'pflog0', 'pfsync0', 'enc0', 'faith0', 'tun1', 'tap0',
  'bridge0', 'epair0a', 'vm-public'];
const resolvers = '# nameserver 192.0.2.99\nsearch test.invalid\n' +
  'nameserver 192.0.2.1 # local\n\tnameserver\t2001:db8::53\n';
const ssid = 'Cafe #1 [a.*]';
const connect = ['wifi-connect', ssid, '--passphrase-stdin'];
const secret = '  $foo #100%&*  ';
const explicit = ['--iface', 'wlan0'];

try {
  fs.mkdirSync(etc);
  fs.mkdirSync(bin);
  fs.writeFileSync(resolv, resolvers);
  mock('ifconfig', `[ "$LC_ALL" = C ]
case "$1" in
-a)
  [ "$#" -eq 1 ]
  cat <<'EOF'
em0: flags=8863<UP,BROADCAST>
    inet 192.0.2.42 netmask 0xffffff00
    inet6 fe80::42%em0 prefixlen 64
    inet6 2001:db8::42 prefixlen 64
    status: active
${pseudo.map(name => `${name}: flags=8049<UP>\n    inet 127.0.0.1`).join('\n')}
wlan0: flags=8843<UP,BROADCAST>
    ssid Home channel 6
    status: no carrier
EOF
  ;;
-l) [ "$#" -eq 1 ]; printf '%s\\n' "$IFACES" ;;
*)
  if [ "$#" -eq 2 ] && [ "$2" = scan ]; then
    [ "\${FAIL_ACTIVE_SCAN:-0}" = 0 ] || exit 1
    printf '%s: Cafe 2437 MHz (fresh)\\n' "$1"
  elif [ "$#" -eq 3 ] && [ "$2" = list ] && [ "$3" = scan ]; then
    printf '%s: Cafe 2437 MHz (cached)\\n' "$1"
  else
    exit 3
  fi
  ;;
esac`);
  mock('sysrc', `[ "$1" = -n ] && [ "$#" -eq 2 ] || exit 2
case "$2" in
  ifconfig_DEFAULT)
    [ -n "\${RC_DEFAULT:-}" ] || exit 1
    printf '%s\\n' "$RC_DEFAULT"
    ;;
  ifconfig_*)
    [ -n "\${RC_WPA:-}" ] || exit 1
    printf '%s\\n' "$RC_WPA"
    ;;
  *) exit 1 ;;
esac`);
  mock('route', `[ "$*" = "-n get default" ] && [ "\${NO_ROUTE:-0}" = 0 ] || exit 1
printf '   route to: default\\n    gateway: 192.0.2.254\\n  interface: em0\\n'`);
  for (const name of ['service', 'other-service', 'dhclient']) {
    mock(name, `printf '%s\\n' "${name} $*" >> "$ACTIONS"`);
  }
  mock('mktemp', `[ "\${NO_TEMP:-0}" = 0 ] || exit 91
PATH=/usr/bin:/bin
exec mktemp "$@"`);

  check('POSIX shell syntax, LF endings, 0755 scripts and byte-for-byte overlay parity', () => {
    const syntax = run(['-n', script]);
    assert.equal(syntax.status, 0, syntax.stderr);
    assert.deepEqual(fs.readFileSync(scriptPath), fs.readFileSync(overlayPath));
    for (const file of [scriptPath, overlayPath, fileURLToPath(import.meta.url)]) {
      assert.doesNotMatch(read(file), /\r/, `expected LF in ${file}`);
    }
    for (const file of [scriptPath, overlayPath]) {
      if (process.platform === 'win32') {
        const mode = spawnSync(shell, ['-c', 'PATH=/usr/bin:/bin; stat -c %a "$0"', posix(file)],
          { encoding: 'utf8' });
        assert.equal(mode.stdout.trim(), '755', mode.stderr);
      } else {
        assert.equal(fs.statSync(file).mode & 0o777, 0o755);
      }
    }
  });

  check('help documents all commands and safe passphrase input', () => {
    const help = invoke(['--help']);
    assert.equal(invoke(['-h']), help);
    for (const term of ['Usage: ame-net', 'status', 'scan', 'wifi-connect', '--passphrase-stdin',
      '--open', '--hidden', 'dhcp', 'dns', '--dry-run']) assert.ok(help.includes(term), term);
  });

  check('status filters pseudo interfaces and reports links, addresses, route and DNS', () => {
    const status = invoke([]);
    assert.equal(invoke(['status']), status);
    assert.match(status, /^em0 .*ethernet.*active.*192\.0\.2\.42.*fe80::42%em0.*2001:db8::42/m);
    assert.match(status, /^wlan0 .*wifi.*no carrier.*IPv4: -.*IPv6: -/m);
    assert.match(status, /Default route: 192\.0\.2\.254/);
    assert.match(status, /DNS: 192\.0\.2\.1, 2001:db8::53/);
    for (const name of [...pseudo, '127.0.0.1', '192.0.2.99']) assert.ok(!status.includes(name), name);
    const missing = invoke([], '', { NO_ROUTE: '1', AMEOS_RESOLV_CONF: posix(path.join(etc, 'absent')) });
    assert.match(missing, /Default route: none\nDNS: none/);
  });

  check('scan runs active discovery first, falls back to cached list scan with notice, and explains missing Wi-Fi', () => {
    assert.equal(invoke(['scan'], '', { IFACES: 'em0 wlan5 wlan0' }), 'wlan5: Cafe 2437 MHz (fresh)\n');
    const wired = { IFACES: 'lo0 em0' };
    assert.equal(invoke(['scan', '--iface', 'wifi-1.0_test'], '', wired), 'wifi-1.0_test: Cafe 2437 MHz (fresh)\n');
    const fallback = run(['scan', '--iface', 'wlan0'], '', { FAIL_ACTIVE_SCAN: '1' });
    assert.equal(fallback.status, 0, fallback.stderr);
    assert.equal(fallback.stdout, 'wlan0: Cafe 2437 MHz (cached)\n');
    assert.match(fallback.stderr, /cached scan results/i);
    assert.match(reject(['scan'], '', wired), /no wlan interface/i);
    assert.match(reject(connect, secret, wired), /no wlan interface/i);
    assert.equal(fs.existsSync(wpa), false);
    assert.equal(read(log), '');
  });

  check('Wi-Fi dry run validates stdin without creating files, leaking secrets or restarting', () => {
    const out = invoke([...connect, '--dry-run'], secret + '\r\n', { NO_TEMP: '1' });
    assert.match(out, /would update .*wpa_supplicant\.conf/);
    assert.match(out, /would run: service netif restart wlan0/);
    assert.ok(!out.includes(secret.trim()));
    assert.match(reject([...connect, '--dry-run'], 'short\n', { NO_TEMP: '1' }), /passphrase/);
    assert.deepEqual(fs.readdirSync(etc), ['resolv.conf']);
    assert.equal(read(log), '');
  });

  check('WPA creation preserves a single literal stdin line, assigns priority>=10, installs mode 0600 and restarts netif', () => {
    const out = invoke(connect, secret + '\r\nignored second line\n');
    assert.ok(!out.includes(secret.trim()));
    assert.equal(read(wpa), `network={\n    ssid="${ssid}"\n    priority=10\n    psk="${secret}"\n}\n`);
    if (process.platform !== 'win32') assert.equal(fs.statSync(wpa).mode & 0o777, 0o600);
    assert.equal(read(log), 'service netif restart wlan0\n');
  });

  check('updates only exact SSIDs, removes duplicates, raises priority above saved blocks, preserves scan_ssid=1 and is byte-idempotent', () => {
    const other = `# saved networks
ctrl_interface=/var/run/wpa_supplicant
network={
    ssid="Cafe #1 a"
    psk="keep this"
    priority=5
}
network={
    ssid="${ssid} guest"
    key_mgmt=NONE
    priority=14
}
`;
    const existing = other + read(wpa) +
      ` network = { # duplicate\n  ssid = "${ssid}" # old\n  scan_ssid=1\n  psk="old password"\n }\ncountry=US\n`;
    fs.writeFileSync(wpa, existing);
    const key = 'x'.repeat(63);
    const args = [...connect, '--iface', 'wlan3'];
    const env = { AMEOS_SERVICE_BIN: posix(path.join(bin, 'other-service')) };
    const plan = invoke([...args, '--dry-run'], key, { ...env, NO_TEMP: '1' });
    assert.ok(!plan.includes(key) && !plan.includes(secret));
    assert.equal(read(wpa), existing);
    assert.equal(read(log), '');
    for (let i = 0; i < 2; i++) {
      invoke(args, key, env);
      assert.equal(
        read(wpa),
        other + `country=US\nnetwork={\n    ssid="${ssid}"\n    scan_ssid=1\n    priority=15\n    psk="${key}"\n}\n`,
      );
    }
    assert.equal(read(log), 'other-service netif restart wlan3\n'.repeat(2));
  });

  check('open Wi-Fi removes the old PSK, preserves hidden scan_ssid=1 and uses key_mgmt=NONE', () => {
    invoke(['wifi-connect', ssid, ...explicit, '--open']);
    assert.ok(read(wpa).endsWith(`network={\n    ssid="${ssid}"\n    scan_ssid=1\n    priority=15\n    key_mgmt=NONE\n}\n`));
    assert.ok(!read(wpa).includes('x'.repeat(63)));
    assert.equal(read(log), 'service netif restart wlan0\n');
    invoke(['wifi-connect', 'StealthNet', ...explicit, '--open', '--hidden']);
    assert.ok(read(wpa).endsWith('network={\n    ssid="StealthNet"\n    scan_ssid=1\n    priority=16\n    key_mgmt=NONE\n}\n'));
  });

  check('wifi-connect rejects interfaces lacking WPA in rc.conf before modifying files', () => {
    const before = read(wpa);
    const errNoWpa = reject([...connect, ...explicit], secret, { RC_WPA: 'DHCP' });
    assert.match(errNoWpa, /sysrc ifconfig_wlan0\+="WPA"/);
    const errUnset = reject([...connect, '--iface', 'wlan-1.0'], secret, { RC_WPA: '' });
    assert.match(errUnset, /sysrc ifconfig_wlan_1_0="WPA DHCP"/);
    assert.equal(read(wpa), before);
    assert.equal(read(log), '');
  });

  check('refuses symlinked wpa_supplicant.conf and resolv.conf destinations', () => {
    const targetWpa = path.join(etc, 'real-wpa.conf');
    const targetResolv = path.join(etc, 'real-resolv.conf');
    const linkWpa = path.join(etc, 'link-wpa.conf');
    const linkResolv = path.join(etc, 'link-resolv.conf');
    fs.writeFileSync(targetWpa, 'keep-wpa\n');
    fs.writeFileSync(targetResolv, 'nameserver 1.1.1.1\n');
    let symlinkCreated = false;
    try {
      fs.symlinkSync(targetWpa, linkWpa);
      fs.symlinkSync(targetResolv, linkResolv);
      symlinkCreated = true;
    } catch (err) {
      if (process.platform === 'win32' && (err.code === 'EPERM' || err.code === 'EACCES')) {
        // Windows without Developer Mode cannot create NTFS symlinks; verify via POSIX ln -s fallback or skip.
        const ln = spawnSync(shell, ['-c', 'PATH=/usr/bin:/bin; ln -s "$1" "$2" && ln -s "$3" "$4"', '_',
          posix(targetWpa), posix(linkWpa), posix(targetResolv), posix(linkResolv)], { encoding: 'utf8' });
        symlinkCreated = ln.status === 0 && spawnSync(shell, ['-c', '[ -L "$1" ]', '_', posix(linkWpa)]).status === 0;
      } else {
        throw err;
      }
    }
    if (symlinkCreated) {
      assert.match(
        reject([...connect, ...explicit], secret, { AMEOS_WPA_CONF: posix(linkWpa) }),
        /symlinked configuration file/i,
      );
      assert.match(
        reject(['dns', 'set', '1.1.1.1'], '', { AMEOS_RESOLV_CONF: posix(linkResolv) }),
        /symlinked configuration file/i,
      );
      assert.equal(read(targetWpa), 'keep-wpa\n');
      assert.equal(read(targetResolv), 'nameserver 1.1.1.1\n');
      assert.equal(read(log), '');
    }
    fs.rmSync(linkWpa, { force: true });
    fs.rmSync(linkResolv, { force: true });
    fs.rmSync(targetWpa, { force: true });
    fs.rmSync(targetResolv, { force: true });
  });

  check('rejects unsafe SSIDs, option conflicts and secrets in argv', () => {
    const before = read(wpa);
    for (const bad of ['', '"', 'ab\\cd', 'a\n}', 'a\tb', 'a\rb', '\x7f', 'x'.repeat(33), 'é'.repeat(17)]) {
      assert.match(reject(['wifi-connect', bad, ...explicit, '--open']), /SSID/);
    }
    const argvSecret = 'never-log-this';
    for (const args of [
      ['wifi-connect'], ['wifi-connect', ssid], [...connect, '--open'],
      ['wifi-connect', ssid, '--open', '--passphrase-stdin'],
      [...connect, argvSecret], ['wifi-connect', ssid, '--passphrase', argvSecret],
    ]) assert.ok(!reject(args, secret).includes(argvSecret));
    assert.equal(read(wpa), before);
    assert.equal(read(log), '');
  });

  check('WPA enforces byte boundaries, rejects controls including NUL and keeps invalid input private', () => {
    const before = read(wpa);
    const args = [...connect, ...explicit];
    for (const bad of ['', '1234567', 'x'.repeat(64), 'bad"password', 'bad\\password',
      'password\t1', 'password\r1', 'password\x7f', 'pass\0word', 'passwordé']) {
      const error = reject(args, bad + '\n');
      assert.match(error, /passphrase/);
      if (bad) assert.ok(!error.includes(bad));
    }
    invoke(['wifi-connect', 'a'.repeat(32), ...explicit, '--passphrase-stdin', '--dry-run'], '12345678\n');
    assert.equal(read(wpa), before);
    assert.equal(read(log), '');
    assert.deepEqual(fs.readdirSync(etc).sort(), ['resolv.conf', 'wpa_supplicant.conf']);
  });

  check('dhcp runs dhclient with exactly the requested interface and respects dry run', () => {
    assert.match(invoke(['dhcp', 'em0', '--dry-run']), /would run: dhclient em0/);
    assert.equal(read(log), '');
    invoke(['dhcp', 'em0']);
    assert.equal(read(log), 'dhclient em0\n');
  });

  check('unsafe interfaces and unexpected arguments fail before changes', () => {
    const before = read(wpa);
    for (const name of ['', '-a', 'wlan0;id', 'wlan0\nem0', 'wlan 0', '../em0']) {
      reject(['scan', '--iface', name]);
      reject(['wifi-connect', ssid, '--open', '--iface', name]);
      reject(['dhcp', name]);
    }
    for (const args of [['scan', '--iface'], ['scan', '--open'], ['status', 'x'], ['unknown'],
      ['dhcp'], ['dhcp', 'em0', '-a'], ['dns', 'list', 'x'], ['dns', 'set']]) reject(args);
    assert.equal(read(wpa), before);
    assert.equal(read(log), '');
  });

  check('dns list and dns set handle IPv4, compressed and full IPv6 with mode 0644', () => {
    assert.equal(invoke(['dns']), '192.0.2.1\n2001:db8::53\n');
    assert.equal(invoke(['dns', 'list']), invoke(['dns', '--dry-run']));
    const ips = ['203.0.113.255', '2001:DB8::53', '::1', '1:2:3:4:5:6:7:8', 'fe80::', '::ffff:192.0.2.1'];
    const expected = ips.map(ip => `nameserver ${ip}\n`).join('');
    const plan = invoke(['dns', 'set', ...ips, '--dry-run'], '', { NO_TEMP: '1' });
    assert.ok(plan.includes(expected));
    assert.equal(read(resolv), resolvers);
    invoke(['dns', 'set', ...ips]);
    assert.equal(read(resolv), expected);
    assert.equal(invoke(['dns', 'list']), ips.join('\n') + '\n');
    if (process.platform !== 'win32') assert.equal(fs.statSync(resolv).mode & 0o777, 0o644);
  });

  check('invalid DNS servers cannot overwrite the resolver configuration', () => {
    const before = read(resolv);
    for (const bad of ['', '999.1.1.1', '1.2.3', '1.2.3.4.5', '01.2.3.4', '1.2.3.-1',
      '1.2.3.4\n8.8.8.8', '::1\n', '::1%em0', '2001:xyz::1', ':', ':::1', '1::2::3',
      '12345::', '1:2:3', '1:2:3:4:5:6:7:8:9', '1:2:3:4:5:6:7::8', '::ffff:256.0.0.1']) {
      assert.match(reject(['dns', 'set', '192.0.2.1', bad]), /IP address/);
    }
    reject(['dns', 'set', '999.1.1.1', '--dry-run']);
    assert.equal(read(resolv), before);
  });

  check('an unterminated network block aborts safely, even during dry run', () => {
    const broken = 'network={\n    ssid="incomplete"\n';
    fs.writeFileSync(wpa, broken);
    for (const flags of [[], ['--dry-run']]) {
      assert.match(reject([...connect, ...explicit, ...flags], secret), /configuration/);
      assert.equal(read(wpa), broken);
    }
    assert.equal(read(log), '');
  });

  check('failed same-directory renames leave both originals intact and clean up temporary files', () => {
    mock('mv', `[ "$1" != -f ] || shift
[ "\${1%/*}" = "\${2%/*}" ] && [ "$1" != "$2" ] || exit 2
[ "$(cat "$2")" = previous ] || exit 3
case "$2" in
  "$AMEOS_WPA_CONF") grep -q '^    psk="12345678"$' "$1" || exit 4 ;;
  "$AMEOS_RESOLV_CONF") [ "$(cat "$1")" = "nameserver ::1" ] || exit 5 ;;
  *) exit 6 ;;
esac
exit 73`);
    fs.writeFileSync(wpa, 'previous\n');
    fs.writeFileSync(resolv, 'previous\n');
    for (const args of [[...connect, ...explicit], ['dns', 'set', '::1']]) {
      const r = run(args, '12345678\n');
      assert.equal(r.status, 73, r.stderr);
      assert.equal(read(wpa), 'previous\n');
      assert.equal(read(resolv), 'previous\n');
      assert.deepEqual(fs.readdirSync(etc).sort(), ['resolv.conf', 'wpa_supplicant.conf']);
      assert.equal(read(log), '');
    }
  });

  console.log(`\n${passed} ame-net checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-net-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
