# SPDX-License-Identifier: BSD-2-Clause
# FreeBSD amd64 loadable kernel module (`ame_backlight.ko`) with `#![no_std]` Rust core.

KMOD=		ame_backlight
SRCS=		ame_backlight_shim.c
OBJS+=		ame_backlight_rs.o
CLEANFILES+=	ame_backlight_rs.o

RUSTC?=		rustc
RUST_TARGET?=	x86_64-unknown-none
RUSTFLAGS_KMOD=	--target ${RUST_TARGET} --crate-type=lib --emit=obj \
		--edition=2021 -O -C panic=abort -C code-model=kernel \
		-C relocation-model=static -C force-unwind-tables=no \
		-C llvm-args=-disable-memcpy-idiom \
		-C llvm-args=-max-store-memcpy=256 \
		-C llvm-args=-max-store-memset=256 --cfg kmod

ame_backlight_rs.o: ${.CURDIR}/src/lib.rs
	${RUSTC} ${RUSTFLAGS_KMOD} ${.CURDIR}/src/lib.rs -o ${.TARGET}

.include <bsd.kmod.mk>
