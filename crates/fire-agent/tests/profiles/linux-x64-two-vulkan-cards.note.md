# linux-x64-two-vulkan-cards.json

**Derived** on 2026-11-15, by a script, from a profile of this repository: Linux on x86-64, two NVIDIA cards
the Vulkan loader enumerates and no CUDA status. **No machine like this exists in the project**, so
this file is a fixture for planning and **never evidence about hardware**. It is what
`fire plan` is run on to show that a plan on a machine with two cards on the Vulkan build names its one card
by the Vulkan UUID (spec F04, D-F04-117; F10, D-F10-63).

What was changed, and nothing else:

- from crates/fire-eval/fixtures/eval/profiles/server-two-24gb-cards.json
- gpus[0].backends.vulkan, gpus[1].backends.vulkan: unknown -> ok (as the probe reports when the Vulkan loader enumerates the card)
- gpus[0].backends.cuda, gpus[1].backends.cuda: ok -> unknown (so no CUDA build applies)
- gpus[0].vulkan_uuid, gpus[1].vulkan_uuid: made-up identifiers, where the profile had none
- unknown: the two entries saying the Vulkan UUIDs were not read, removed
