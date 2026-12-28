# windows-x64-nvidia-cuda.json

**Derived** on 2026-11-15, by a script, from a profile of this repository: Windows on x86-64, a 12 GiB NVIDIA card with CUDA 13.5. **No machine like
this exists in the project**, so this file is a fixture for planning and **never
evidence about hardware**. It is what `fire plan` is run on to show that the family gets a whole plan
(spec F09, D-F09-71, A-F09-41).

What was changed, and nothing else:

- from crates/fire-probe/tests/profiles/this-machine.json (the recorded Windows 10 desktop)
- gpus: an NVIDIA card added before the integrated one: compute capability 8.9, 12 GiB, 11 GiB free, driver 591.44 for CUDA 13.5, CUDA, Vulkan and DirectML usable, drives the display
- unknown: the entry saying no NVIDIA device was described removed
- memory.measured_bandwidth_gbps: not measured -> 40, a written figure and no measurement (the recorded desktop's DDR3 states 51.2 in theory): a plan that splits a model needs it for the layers in system memory
