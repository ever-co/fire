# linux-x64-vulkan.json

**Derived** on 2026-11-15, by a script, from a profile of this repository: Linux on x86-64, one NVIDIA card the Vulkan loader enumerates. **No machine like
this exists in the project**, so this file is a fixture for planning and **never
evidence about hardware**. It is what `fire plan` is run on to show that the family gets a whole plan
(spec F09, D-F09-71, A-F09-41).

What was changed, and nothing else:

- from crates/fire-probe/tests/profiles/linux-nvidia-server.json
- gpus: the first card only (NVIDIA L40S, 48 GiB)
- gpus[0].backends.vulkan: unknown -> ok (as the probe reports when the Vulkan loader enumerates the card)
- unknown: entries about the second card removed
