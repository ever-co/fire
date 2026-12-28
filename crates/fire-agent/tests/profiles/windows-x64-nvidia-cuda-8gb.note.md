# windows-x64-nvidia-cuda-8gb.json

**Derived** on 2026-11-15, by a script, from a profile of this repository: Windows on x86-64, an 8 GiB NVIDIA card with CUDA 13.5, where the larger models split. **No machine like
this exists in the project**, so this file is a fixture for planning and **never
evidence about hardware**. It is what `fire plan` is run on to show that the family gets a whole plan
(spec F09, D-F09-71, A-F09-41).

What was changed, and nothing else:

- from windows-x64-nvidia-cuda.json (itself derived from crates/fire-probe/tests/profiles/this-machine.json)
- gpus[0]: an 8 GiB card of the same generation, 7 GiB free, 115 W; everything else as there
