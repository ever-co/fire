# F22 implementation and qualification plan

Follow the [runtime contract](spec.md), the [operator guide](../../docs/live-brain.md)
and [F21 build sequence](../../packaging/live/README.md). Every capability below has
a separate success criterion. A failure in a faster path must leave an independent
slower path available.

## Delivery sequence

1. **Compile the policy.** K21 checks that each ordered brain exists in the catalogue,
   the weight pin belongs to that brain, and platform-specific variants refer to signed
   archives with safe relative binary paths and known argument substitutions. Compile
   `files/brains/live.json` into the release. Test a valid compilation, duplicate or
   missing references, unsafe arguments and post-signature changes.
2. **Prepare the image.** Verify that release with the real client in an empty state.
   Include exactly the primary 4B model, CPU runtime and Vulkan runtime. Export the
   smaller setup model and other eligible downloads to the F23 catalogue. Check for
   duplicate content by digest. Preserve an independent 5 GiB system budget.
3. **Select the local model.** Apply explicit and saved choices before the Live default.
   Read the verified release and probe the running computer. Filter ordered models by
   signed requirements and available memory. Resolve read-only base assets first.
   Bound and verify any scratch copies. Never launch a program directly from the cache.
4. **Select and validate the runtime.** Match a known hardware GPU to the verified
   runtime's device index. Check the Vulkan API and reserve memory before computing
   layers. Reject an uncertain match. Start the server on loopback and require a
   schema-valid answer. End the failed GPU child before a CPU retry. A missing runtime
   or exhausted retry budget must be visible to the caller.
5. **Produce an install plan.** Give the model a bounded list of admissible choices,
   measured hardware facts and remaining memory. Validate the returned action, retain
   deterministic safety checks and present the plan for review. The planner owns the
   process. Reap it before the executor measures the served model.
6. **Install and serve.** Use the approved recipe with normal consent. Verify existing
   store content, adopt eligible media and fetch missing files only from approved
   sources. Keep partial transfers on the same filesystem as the final store. Activate
   an engine only after verification. Require a real authenticated completion and
   revoke the test key during cleanup.

## Test matrix

| Fixture | Required observation |
| --- | --- |
| 4B weights, CPU only, disconnected | Two validated local calls in the reference plan and a review screen. An approved offline setup can serve the included weights. |
| 4B ineligible, preloaded smaller model | Select an eligible smaller model from the signed order. Do not ignore a user pin. |
| No usable local weights | Diagnostic reports failure. Normal planning can use KB defaults. No hosted provider is contacted implicitly. |
| Modified archive, symlink or truncated weights | No execution of the bad input. Report the reason and test the independent fallback. |
| Intel or AMD integrated graphics | Do not count shared RAM twice. Record layer count, memory pressure and whether CPU recovery was needed. |
| AMD, Intel or NVIDIA discrete GPU | Verify a physical Vulkan device and the runtime index, then record an actual validated inference with nonzero offload. |
| Software Vulkan, ambiguous devices, unsupported driver | Exclude unverifiable adapters. Demonstrate CPU inference without a CUDA dependency. |
| Busy or low-memory device | Respect the reserve. A failed trial must not activate unverified settings or leave another inference process behind. |
| Second PC using the same USB | Derive a new hardware profile. Reuse verified content without reusing the previous PC's API key, approvals or active plan. |

## Comparing setup model sizes

Use the same signed KB, prompts and hardware profiles for a KB-only control, the
preloaded 2B option and the embedded 4B default. Add a 9B candidate only when a
compatible verified pin and sufficient space are available. For each profile record
the candidate list, independently expected admissible choices, final validated
selection, abstention reason, explanation accuracy, rejected actions, time to first
decision, peak RAM and GPU memory, and bytes read from USB. Keep cold and warm runs
separate. Report cases where a valid explanation disagrees with the estimator.

Reject any path that installs without approval or acts outside an approved recipe.
Compare decision quality and latency only after that check. The CPU development
fixture establishes that the local path runs. It cannot settle the size comparison
or substitute for per-device qualification.
