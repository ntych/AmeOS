// SPDX-License-Identifier: BSD-2-Clause
// Verify AmeOS Rust KLD build orchestration, FreeBSD Makefiles, C shims, and
// emitted x86_64-unknown-none kernel-mode ELF64 `.o` ABI guarantees.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const source = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const kmodDir = path.join(source, 'kmod');
const scriptPath = path.join(kmodDir, 'build-kmod.sh');
const tmpRoot = fs.realpathSync(os.tmpdir());
const temp = fs.mkdtempSync(path.join(tmpRoot, 'ameos-kmod-test-'));
const shell = process.env.AMEOS_SH || (process.platform === 'win32'
  ? path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Git/bin/sh.exe')
  : 'sh');
const posix = v => process.platform === 'win32'
  ? v.replaceAll('\\', '/').replace(/^([A-Za-z]):/, (_, d) => `/${d.toLowerCase()}`)
  : v;
const script = posix(scriptPath);
let passed = 0;

const MODULES = [
  {
    dir: 'ame-null',
    cname: 'ame_null',
    exports: ['ame_null_zero_chunk', 'ame_null_write', 'ame_null_ioctl', 'ame_null_kqfilter'],
  },
  {
    dir: 'ame-backlight',
    cname: 'ame_backlight',
    exports: ['ame_backlight_init', 'ame_backlight_set_levels', 'ame_backlight_ioctl', 'ame_backlight_current'],
  },
  {
    dir: 'ame-led',
    cname: 'ame_led',
    exports: ['ame_led_init', 'ame_led_apply_cmd', 'ame_led_tick', 'ame_led_is_blinking', 'ame_led_current_level'],
  },
  {
    dir: 'ame-coretemp',
    cname: 'ame_coretemp',
    exports: [
      'ame_coretemp_model_supported',
      'ame_coretemp_resolve_tjmax',
      'ame_coretemp_decode_msr',
      'ame_coretemp_validate_throttle_write',
    ],
  },
];

// Only relocation types accepted by FreeBSD `sys/amd64/amd64/elf_machdep.c:elf_reloc_internal()`.
// In particular, `R_X86_64_GOTPCREL` (9), `R_X86_64_32` (10), and GOTPCRELX (41/42) are rejected by kldload.
const FREEBSD_AMD64_SUPPORTED_RELOCS = new Set([
  0,  // R_X86_64_NONE
  1,  // R_X86_64_64
  2,  // R_X86_64_PC32
  4,  // R_X86_64_PLT32
  6,  // R_X86_64_GLOB_DAT
  7,  // R_X86_64_JMP_SLOT
  8,  // R_X86_64_RELATIVE
  11, // R_X86_64_32S
  37, // R_X86_64_IRELATIVE
]);

// Only FreeBSD kernel builtins and our C shim panic trampoline may remain UNDEF.
const ALLOWED_UNDEF = new Set([
  'ame_kmod_panic',
  'memcpy',
  'memmove',
  'memset',
  'memcmp',
  'bcmp',
]);

function run(args, env = {}) {
  const fullEnv = { ...process.env, ...env };
  if (process.platform === 'win32') {
    fullEnv.PATH = `/mingw64/bin:/usr/bin:/bin:${fullEnv.PATH}`;
  }
  const result = spawnSync(shell, args, {
    cwd: path.dirname(source), encoding: 'utf8', timeout: 60000, env: fullEnv,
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

/**
 * Minimal pure-JS ELF64 parser for x86_64 relocatable kernel objects.
 * Verifies:
 *  - ELF64 LE ET_REL EM_X86_64 header
 *  - Zero R_X86_64_32 (type 10) relocations (incompatible with amd64 KERNBASE)
 *  - Every expected exported C ABI function symbol is defined globally
 *  - Zero disallowed undefined symbols (no core::panicking, std, unwind, etc.)
 */
function inspectKernelElf64(filePath, expectedExports) {
  const buf = fs.readFileSync(filePath);
  assert.ok(buf.length >= 64, `${filePath}: truncated ELF header`);
  assert.equal(buf[0], 0x7f);
  assert.equal(buf.toString('ascii', 1, 4), 'ELF');
  assert.equal(buf[4], 2, `${filePath}: expected ELFCLASS64`);
  assert.equal(buf[5], 1, `${filePath}: expected little-endian ELFDATA2LSB`);
  assert.equal(buf.readUInt16LE(16), 1, `${filePath}: expected ET_REL`);
  assert.equal(buf.readUInt16LE(18), 62, `${filePath}: expected EM_X86_64`);

  const shoff = Number(buf.readBigUInt64LE(40));
  const shentsize = buf.readUInt16LE(58);
  const shnum = buf.readUInt16LE(60);
  const sections = [];
  for (let i = 0; i < shnum; i++) {
    const off = shoff + i * shentsize;
    sections.push({
      type: buf.readUInt32LE(off + 4),
      offset: Number(buf.readBigUInt64LE(off + 24)),
      size: Number(buf.readBigUInt64LE(off + 32)),
      link: buf.readUInt32LE(off + 40),
      entsize: Number(buf.readBigUInt64LE(off + 56)),
    });
  }

  // Check relocations (SHT_RELA = 4): enforce FreeBSD amd64 KLD loader's exact allowlist!
  for (const sec of sections) {
    if (sec.type !== 4 || sec.entsize < 24) continue;
    for (let pos = 0; pos + sec.entsize <= sec.size; pos += sec.entsize) {
      const rInfo = buf.readBigUInt64LE(sec.offset + pos + 8);
      const rType = Number(rInfo & 0xffffffffn);
      assert.ok(
        FREEBSD_AMD64_SUPPORTED_RELOCS.has(rType),
        `${filePath}: unsupported ELF64 relocation type ${rType} (rejected by FreeBSD amd64 elf_reloc_internal)`,
      );
    }
  }

  // Parse symbol table (SHT_SYMTAB = 2)
  const symtab = sections.find(s => s.type === 2);
  assert.ok(symtab && symtab.entsize >= 24, `${filePath}: missing SHT_SYMTAB`);
  const strtab = sections[symtab.link];
  assert.ok(strtab, `${filePath}: missing linked strtab`);
  const readStr = idx => {
    const start = strtab.offset + idx;
    let end = start;
    while (end < strtab.offset + strtab.size && buf[end] !== 0) end++;
    return buf.toString('utf8', start, end);
  };

  const definedGlobals = new Set();
  const undefinedSyms = [];
  for (let pos = 0; pos + symtab.entsize <= symtab.size; pos += symtab.entsize) {
    const stName = buf.readUInt32LE(symtab.offset + pos);
    const stInfo = buf[symtab.offset + pos + 4];
    const stShndx = buf.readUInt16LE(symtab.offset + pos + 6);
    const bind = stInfo >> 4;
    const name = readStr(stName);
    if (!name) continue;
    if (stShndx === 0) {
      if (bind !== 0) undefinedSyms.push(name);
    } else if (bind === 1 || bind === 2) {
      definedGlobals.add(name);
    }
  }

  for (const sym of expectedExports) {
    assert.ok(definedGlobals.has(sym), `${filePath}: missing exported C ABI symbol ${sym}`);
  }
  for (const undef of undefinedSyms) {
    assert.ok(
      ALLOWED_UNDEF.has(undef),
      `${filePath}: unexpected undefined runtime symbol '${undef}' (must be panic-free #![no_std])`,
    );
  }
}

function findKernelRustc() {
  const candidates = [];
  if (process.env.AMEOS_RUSTC_BIN) candidates.push(process.env.AMEOS_RUSTC_BIN);
  if (process.platform === 'win32') {
    const home = process.env.USERPROFILE || os.homedir();
    const gnuRustc = path.join(home, '.rustup/toolchains/stable-x86_64-pc-windows-gnu/bin/rustc.exe');
    if (fs.existsSync(gnuRustc)) candidates.push(gnuRustc);
  }
  candidates.push('rustc');

  for (const bin of candidates) {
    const probe = spawnSync(bin, ['--print', 'target-libdir', '--target', 'x86_64-unknown-none'], {
      encoding: 'utf8', timeout: 10000,
    });
    if (probe.status === 0) {
      const libdir = probe.stdout.trim();
      if (libdir && fs.existsSync(libdir)) return bin;
    }
  }
  return null;
}

try {
  check('POSIX syntax, LF endings, FreeBSD Makefiles, C shims, and --plan pass for all 4 KLD drivers', () => {
    assert.equal(run(['-n', script]).status, 0);
    assert.doesNotMatch(fs.readFileSync(scriptPath, 'utf8'), /\r/);

    const plan = run([script, '--plan']);
    assert.equal(plan.status, 0, plan.stderr);
    for (const m of MODULES) {
      assert.match(plan.stdout, new RegExp(`${m.dir} -> ${m.cname}_rs\\.o \\+ ${m.cname}_shim\\.c -> ${m.cname}\\.ko`));
      const mk = fs.readFileSync(path.join(kmodDir, m.dir, 'Makefile'), 'utf8');
      const shim = fs.readFileSync(path.join(kmodDir, m.dir, `${m.cname}_shim.c`), 'utf8');
      const rs = fs.readFileSync(path.join(kmodDir, m.dir, 'src/lib.rs'), 'utf8');
      for (const txt of [mk, shim, rs]) assert.doesNotMatch(txt, /\r/);
      assert.match(mk, new RegExp(`^KMOD=\\s*${m.cname}$`, 'm'));
      assert.match(mk, /\.include <bsd\.kmod\.mk>/);
      assert.match(mk, /x86_64-unknown-none/);
      assert.match(mk, /-C code-model=kernel/);
      assert.match(shim, /ame_kmod_panic/);
    }
  });

  check('rejects unknown modules, missing --outdir, and non-FreeBSD --build-ko cleanly', () => {
    for (const args of [
      ['--plan', '--modules', 'ame-bogus'],
      ['--build-obj'],
      ['--build-ko'],
    ]) {
      const r = run([script, ...args]);
      assert.notEqual(r.status, 0, `expected failure for ${JSON.stringify(args)}`);
      assert.match(r.stderr, /build-kmod:/);
    }
    if (process.platform !== 'freebsd') {
      const ko = run([script, '--build-ko', '--outdir', posix(path.join(temp, 'ko-out'))]);
      assert.notEqual(ko.status, 0);
      assert.match(ko.stderr, /requires a native FreeBSD host/);
    }
  });

  const rustc = findKernelRustc();
  if (rustc) {
    check('all 4 Rust drivers emit valid kernel-mode ELF64 .o objects (FreeBSD amd64 reloc allowlist, zero libcore UNDEF)', () => {
      const out = path.join(temp, 'obj-out');
      const r = run([script, '--build-obj', '--outdir', posix(out), '--rustc', posix(rustc)]);
      assert.equal(r.status, 0, r.stderr);
      for (const m of MODULES) {
        const obj = path.join(out, `${m.cname}_rs.o`);
        assert.ok(fs.existsSync(obj), `missing ${obj}`);
        inspectKernelElf64(obj, m.exports);
      }
    });
  } else if (process.env.AMEOS_REQUIRE_KMOD_ELF === '1') {
    assert.fail('AMEOS_REQUIRE_KMOD_ELF=1 set, but x86_64-unknown-none rustc target was not found');
  } else {
    console.log('# note: x86_64-unknown-none rustc target not installed locally; skipping ELF64 object check');
  }

  console.log(`\n${passed} kmod checks passed.`);
} finally {
  assert.equal(path.dirname(fs.realpathSync(temp)), tmpRoot);
  assert.ok(path.basename(temp).startsWith('ameos-kmod-test-'));
  fs.rmSync(temp, { recursive: true, force: true });
}
