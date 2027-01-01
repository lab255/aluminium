#!/usr/bin/env bash
# The linker for bench-place.py: links what rustc gives it four times, the
# code of each program moved by 0, 16, 32 and 48 bytes, as
# $PLACE_OUT/<bytes>, with the linker's map beside each (<bytes>.map). rustc
# gets the one that is not moved.
#
# An object of so many bytes is put in front of all code but the C runtime's
# start, which may be aligned to 64 bytes (it is on arm64) and would swallow
# it. Only lld takes an order of symbols, so it is Rust's own that links, as it
# does by default on x86-64 Linux.
set -euo pipefail
: "${PLACE_OUT:?}"

args=("$@") at=
for i in "${!args[@]}"; do
  [[ ${args[$i]} == -o ]] && at=$((i + 1))
done
[[ -n $at ]] || { echo "bench-place-cc: no -o among the arguments" >&2; exit 2; }
wanted=${args[$at]}

host=$(rustc -vV | sed -n 's/^host: //p')
lld=$(rustc --print sysroot)/lib/rustlib/$host/bin/gcc-ld
printf '%s\n' _start deregister_tm_clones bench_place_pad >"$PLACE_OUT/order"
for bytes in 0 16 32 48; do
  args[at]=$PLACE_OUT/$bytes
  pad=$PLACE_OUT/pad$bytes
  printf '%s\n' '.section .text.bench_place_pad,"ax",%progbits' \
    '.globl bench_place_pad' 'bench_place_pad:' ".rept $bytes" '.byte 0' .endr \
    '.section .note.GNU-stack,"",%progbits' >"$pad.s"
  cc -c "$pad.s" -o "$pad.o"
  cc "${args[@]}" "$pad.o" -Wl,-u,bench_place_pad \
    "-Wl,--symbol-ordering-file=$PLACE_OUT/order" -Wl,--no-warn-symbol-ordering \
    "-B$lld" -fuse-ld=lld "-Wl,-Map=$PLACE_OUT/$bytes.map"
done
cp "$PLACE_OUT/0" "$wanted"
