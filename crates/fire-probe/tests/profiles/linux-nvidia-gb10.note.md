# linux-nvidia-gb10.json

**Written** by hand on 2026-12-13 from published facts. **The project owns no GB10**, so this file
is a fixture for planning and **never evidence about hardware**: no probe has run on such a machine,
and nothing may cite it as a measurement.

What it describes: an NVIDIA GB10 machine (the DGX Spark and the partner boxes), as the probe writes
it since D-F02-85. Ubuntu 24.04 on 64-bit ARM, ten Cortex-X925 and ten Cortex-A725 cores, 121.7 GiB
of memory that the processor and the graphics processor share, one NVMe volume, mains power.

Where the facts come from:

| Fact | Source |
| --- | --- |
| The management library answers "not supported" for the device's memory and its power limit, and the address is `000f:01:00.0` | [NVIDIA's known issues](https://docs.nvidia.com/dgx/dgx-spark/known-issues.html); the output in [k8s-device-plugin#1482](https://github.com/NVIDIA/k8s-device-plugin/issues/1482), which also gives the driver, CUDA 13.0 and the compute mode |
| Device identifier `2e12`, compute capability 12.1 | the knowledge base's own card and guide for this device |
| Vulkan lists it as an integrated device with the same identifier, version 1.4.312 with a driver of the 580 branch | captures of two such machines in [a public benchmark thread](https://github.com/ggml-org/llama.cpp/discussions/10879#discussioncomment-16142431); the version from a setup guide for driver 580.105.08 |
| Kernel, cores, caches, processor features, the volume | the system information in a [published SPEC CPU 2026 result](https://www.spec.org/cpu2026/results/res2026q2/cpu2026-20260210-00020.html) of a DGX Spark |
| 127,600,524 kB of memory in all | a published serving recipe measured on a DGX Spark; the figure differs by a few GiB between releases of the system |
| A container runtime that hands the device to a container | the maker's page says [its container toolkit is preinstalled and configured for Docker](https://docs.nvidia.com/dgx/dgx-spark/nvidia-container-runtime-for-docker.html) |
| About 116 GiB available when idle | the knowledge base's guide `gb10-memory` |

What is deliberately `null`: everything no published capture of this machine shows, with that reason
in `unknown[]`. A probe there would also list the device's memory heaps.

`crates/fire-probe/src/gpu/one_pool.rs` holds the test that the probe's code turns what the
drivers answer into this file's device. Replace the file with a recorded capture the day
the project can use such a machine.
