# this-machine.json

**Recorded** on 2026-11-13 by `fire probe --json --out …`, on the development machine this crate
was written on: a Windows 10 desktop (build 19045), four-core x86-64 processor, 32 GiB of DDR3,
an integrated Intel graphics processor, one solid-state volume.

It is the fixture `tests/golden.rs` compares a fresh probe against. If the machine really changes
— memory added, a driver updated, a graphics card fitted — record it again with the same command
and say so in the commit message; the test exists to make that a deliberate act.

What it does **not** prove: nothing about NVIDIA, AMD or Apple hardware, nothing about Linux or
macOS, and nothing about a laptop's battery and thermal behaviour. The three written profiles
beside it stand in for those until a machine exists (spec F02, Q-F02-16).

**Brought forward on 2026-11-15, not recorded again** (spec F02, §7). The machine probe gained fields
at M4; they were added here exactly as the probe now reports them on this machine — `null`
or empty, each with its entry in `unknown[]` — and every reading of the 2026-11-13 recording was kept. It was
not recorded again on purpose: the estimator's tests pin their rankings to these readings, and a fresh capture
would move free memory and the swap file and lower the theoretical bandwidth's confidence (D-F02-17's
amendment), none of which is about M4.

The written profiles beside it were brought forward the same way, by a script that adds each new field as
`null` or empty with its reason, except where the written machine already settles the fact (the Ubuntu 24.04
server's C library, glibc 2.39, and its NVIDIA kernel module).

The M4 Windows readers then answered facts this machine had left `null`, and those were brought forward the
same way, from a fresh fast probe: the adapter's bus address — so its id became `gpu:pci:0000:00:02.0` and the
hash moved with it — the sockets, the memory nodes, the power plan, the subsystem guest list, the accelerators (none) and whether
the adapter drives a display. Every other reading is still the 2026-11-13 recording's — the network block
included, on purpose: whether a connection is metered is the connection's and moves (the golden comparison
tolerates it), and this machine's is marked metered, which would make every plan made from this fixture ask
for the metered-network consent.

When the backend status gained `missing` (spec F02, D-F02-16 as amended in section 7), the Vulkan and Level
Zero entries of the adapter's backends became `missing`, as a probe of this machine now reports them: neither
loader is installed here.
