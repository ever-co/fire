# linux-x64-cpu.json

**Derived** on 2026-11-15, by a script, from a profile of this repository: Linux on x86-64, the processor alone. **No machine like
this exists in the project**, so this file is a fixture for planning and **never
evidence about hardware**. It is what `fire plan` is run on to show that the family gets a whole plan
(spec F09, D-F09-71, A-F09-41).

What was changed, and nothing else:

- from crates/fire-probe/tests/profiles/linux-nvidia-server.json
- gpus: removed (both cards), so the best device is the processor
- unknown: entries about gpus removed
- memory.measured_bandwidth_gbps: not measured -> 200, a written figure and no measurement: the processor's speed prior is a fraction of it, and a full probe measures it on a real machine
