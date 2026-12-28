---
title: "Boot Fire from USB"
description: "Which PC to use, what the development image includes, how to start offline and how the USB keeps model downloads separate from personal settings."
---

Fire Live starts a small Debian 13 system and opens Ever Fire Desktop. It uses the hardware
of the computer you boot. The computer used to prepare the drive can have a different
processor, graphics card or operating system.

:::caution[Development image]

This is an experimental x86-64 UEFI image. It uses development signing keys and requires
a current signed knowledge base. It has no production Secure Boot chain. Use a test PC
or the isolated virtual machine described in the build instructions. Leave security settings
on managed computers alone. A drive prepared by someone else can control the entire PC
when booted. Use only a trusted build.

:::

## Before you start

- Choose a USB drive with at least **16,000,000,000 usable bytes**, 512-byte logical
  sectors and less than 2 TiB. Some nominal 16 GB drives are smaller. A fast 32 GB
  or larger device has more room for optional models.
- Use an x86-64 PC with UEFI, USB boot and a display. For the included 4B setup model,
  plan on at least four logical CPUs and 8 GiB of **reported** RAM, with enough free
  memory to run the model alongside the desktop. A 12 or 16 GiB PC leaves more room.
  If system memory is tight, the creator offers a smaller optional setup model.
- The signed development build uses a private test certificate for virtual firmware.
  A retail PC enforcing Secure Boot may refuse it. Keep the test certificate in a
  disposable VM. Never enroll it on a physical machine.
- [Create a drive or image file](/usb-creator). Writing to a physical drive replaces
  all of its contents. Save any files you need elsewhere before selecting that drive.

### Preparing for a PC with less than 8 GiB

The setup model helps Fire choose a plan. The serving model answers requests after
you approve that plan. They can use different weight files.

For example, on a 7 GiB test VM, Fire automatically used the optional **MiniCPM5 2B**
setup model. The resulting plan recommended **Qwen3.5 2B · Q4_K_M** on CPU.
To try this combination without a connection, select both files in the Creator.
They add about 2.84 GB to the base. Other hardware and goals may produce a
different recommendation. Check the exact file and engine in the review before
approving. If they are missing, connect to download them or prepare a new drive.

## Start a session

1. Shut down the PC normally. Connect one prepared Fire drive. Open the computer's
   one-time boot menu and select its UEFI USB entry.
2. Wait while the boot loader starts Linux and checks the compressed system. The first
   boot initializes the creator-marked data area on that same drive. Subsequent boots
   reuse it. A missing marker, duplicate boot drive or unexpected filesystem stops setup.
3. On **Start Fire from USB**, check the USB space and choose how to connect.
   **Start offline** asks NetworkManager to turn off managed connections. Fire waits
   for that change to be confirmed. To connect, choose **Connect to a network…**,
   use the arrow keys and Enter, then exit the list. Choose **Check again** if needed.
   **Start with this connection** keeps the current connection. You can also start
   without changing the existing network settings when no connection is detected.
4. Choose a goal in the [setup view](/setup-view). For a first offline trial, select the
   included Qwen3.5 4B text model. Review the engine, quantization and required files.
   The bundled CPU and Vulkan runtimes are for Linux x86-64. Another quantization,
   engine or model can require extra files. Connect to download them or preload them
   in the creator. A preloaded file still requires the usual consent and integrity checks.
5. Approve only the plan you want. Fire checks whether the reviewed context still
   fits. Extra free memory does not extend it. If a new measurement falls outside the approved
   range, Fire stops. **Review** explains what changed. If the context or available
   memory changed, go to **Step 4 → Measure this machine** first. Then return to
   **Review**, choose **Plan again** and check the new estimates before approving.
   When the checks pass, Fire runs the
   reviewed recipe, tests its service and makes the model available through the
   [local model endpoint](/model-endpoint). You can inspect the result on the dashboard.
6. Use **Fire Live → Restart Fire** to restart the application in the same session.
   Choose **Fire Live → Shut down…** when finished. Wait for power-off before removing
   the drive. The next normal boot can use the computer's installed operating system.

If the desktop stays on the waiting screen, reload the window. It will ask for the
current session again. If it still cannot reach the app, choose **Fire Live → Restart Fire**.

The welcome screen appears once per interactive boot. Restarting Fire in the same
session returns you to setup or the active review. Choosing a network does not approve
a plan, grant a download permission or enable sharing. The network indicator reports
the local adapter state. It cannot guarantee that a download host is reachable.
The offline choice applies to NetworkManager connections from that point onward.
It does not prevent boot-time network activity or control unmanaged adapters.

## Which engine can use the embedded model?

Fire uses llama.cpp for the built-in 4B model. It can try a compatible Vulkan
device and fall back to the CPU. Hardware acceleration needs a working driver.

The image includes llama.cpp for CPU and for Vulkan. Creator can add archives of
other engines, such as Colibri and Strata, to the drive. They do not run the
embedded model, and selecting one does not change the engine used at startup.

## Recover a download

Open **Fire Live → USB storage and downloads…** during setup to check free space,
connection status and the number of partial files. This keeps the current review open.

- If a connection dropped, choose **Connect to a network…**. This can re-enable
  networking after an offline start. Retry the same plan and review its requested files.
  Fire checks stored partials before resuming when the server supports it.
- If the USB is nearly full, choose a smaller model or prepare a larger drive. The
  welcome screen warns below 1 GiB free. A model may require considerably more.
- If a digest or signature fails, obtain a fresh verified copy. For an expired KB, check
  the clock and the trusted update source under **Fire Live → Knowledge base updates…**.
  Alternatively, [prepare a replacement image](/usb-creator#prepare-a-replacement-image)
  and keep the original until the new one has passed a boot test.
- If the system cannot confirm that networking is disabled, the welcome page stays open.
  To require a disconnected session, disconnect the cable and disable any wireless
  connection before continuing. Leaving the network settings unchanged is a separate choice.

## What runs locally

The 5 GiB base includes the graphical shell, networking, Mesa Vulkan drivers, firmware,
Fire, its knowledge base, the Qwen3.5 4B Q4_K_M weights and two pinned runtime archives.
The [local setup brain](/live-brain) advises the recipe planner. It cannot issue arbitrary
system commands. A physical Vulkan device must have a usable driver, enough memory and
a working runtime. A software Vulkan device does not qualify. If acceleration fails,
Fire can use the CPU. If the setup model cannot answer, planning can still use the
knowledge base. The dashboard and local API bind to loopback.

AMD, Intel and NVIDIA hardware need separate qualification. The image carries no CUDA
toolkit or proprietary NVIDIA kernel module. A working graphics display alone does not
prove that inference is GPU accelerated.

## What stays on the drive

The base and optional pack are read-only during normal use. Verified content downloads and
partial transfers use the writable USB cache. That cache is **unencrypted**. Treat the drive
as sensitive if the model files or their identities are private. The live user's home,
settings, local API keys, approvals, run records and active configuration live in RAM.
Shutting down discards them. Booting on another PC requires a fresh probe and review.

If the live session refuses the USB, disconnect duplicate Fire drives and check the
creator's verification result. If KB verification fails, check the clock and the expiry
of the signed bundle. Prepare a fresh image when it expires. Do not remove a signature
or bypass verification. For developers the build and offline test instructions are in
`packaging/live/README.md` in the Fire source tree.
