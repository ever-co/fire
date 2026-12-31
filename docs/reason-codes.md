---
title: "Reason codes"
description: "Every reason code Ever Fire gives: why a setup stopped and with which exit code, why a model was kept out of a plan or what a reader of the plan must know, what is less than whole about how an engine is confined, why a request or a release was refused, why a model is not serving, and what a measurement lacks."
sidebar_position: 10
---

When Fire refuses something, stops, or leaves a model out, it names the reason with a code. The [exit code](/cli#exit-codes) says what kind of thing happened; the reason code says which. A script branches on the code, never on the sentence.

:::note[Status: in development]

This page lists the codes of the current build and what each means.

:::

Where each code appears:

- **A setup or a plan that stopped**: the `reason` of the error document with `--json`, and the line under the action that failed.
- **A model kept out, or a note on a plan**: the plan's `kept out`, `note:`, `ranking:` and `notes:` lines, and the same codes in `fire plan --json`.
- **What confines a program**: the `confined` part of an action in `fire plan`, and the `confined:` line in `fire status`.
- **A request to the model endpoint**: the `reason` of the error document it is answered with, and a video job's `error`. The same codes say why a load was refused, on the `load refused` part of `fire status`'s residency lines and in `fire models`.
- **A model that is not serving**: the `not serving:` part of its line in `fire status`, and `reason` in `fire serve --json` and the local API's status.
- **A request to the local API**: the `reason` of its error document; a command that needs the server says the same way why it could not reach it.
- **What was measured**: the benchmark's record, the tuning, the calibration line of `fire setup`, and step 8 of [the setup page](/setup-view).
- **What the machine shows**: the `warnings:` line of `fire probe`, and the warnings of `fire kb class`.
- **A release that was refused**: the `reason` of `fire kb sync`, `fire update` and `fire install`.

## Why a setup stopped

The second column is the exit code a code ends the command with when it stops a run **before** its first effect — while the plan is made and checked. Codes with 10 are refusals at plan time: the recipe is not offered on this machine, the plan is incomplete, and `fire plan` exits 10 too. **Once the plan is being carried out**, every code ends the command with 14 (`step_failed`, the code as its `reason`), except those whose own exit says more: 13, 15, 17, 23, 24 and 50.

| Code | Exit | Meaning |
|---|---|---|
| `RECIPE_INVALID` | 10 | The recipe does not pass Fire's own check. |
| `VARIANT_NONE` | 10 | No variant of the recipe applies to this machine. See [Platforms](/platforms). |
| `VARIANT_AMBIGUOUS` | 10 | Two variants of the recipe apply at the same priority, so none is selected. |
| `STEP_KIND_NOT_BUILT` | 10 | The recipe holds a step this version of Fire does not carry out. |
| `SAFETY_CLASS_UNDERSTATED` | 10 | The release states a lower safety class for the recipe than Fire computes. |
| `PARAM_UNRESOLVED` | 10 | A parameter of the recipe has no value on this machine. |
| `PARAM_OUT_OF_RANGE` | 10 | A parameter's value is outside the range its recipe allows. |
| `PATH_REFUSED` | 10 | A path or a value the recipe would use is not one Fire accepts. |
| `ARG_MIXED_TEMPLATE` | 10 | An argument of the recipe mixes text and a reference. |
| `PLAN_FACT_NOT_APPLIED` | 10 | The recipe would start the engine without a value the plan was computed for. |
| `DEVICE_NOT_SELECTABLE` | 10 | The engine would use every card of this machine, and the plan is for one it cannot name. See [Platforms](/platforms#a-machine-with-more-than-one-card). |
| `CONSENT_MISSING` | 16 | The action needs a consent that was not given. |
| `CLASS_NOT_ALLOWED` | 16 | The action is of a safety class above what was approved. See [Administrators and restarts](/approvals-and-restarts). |
| `ACTIONS_CHANGED` | 16 | The actions are no longer the ones that were approved. |
| `ESTIMATE_MOVED` | 16 | An estimate the plan was approved on moved out of what was approved, before a large download or a start; the run is back at its review and nothing more was done. It is the run's, not an action's: no action's line carries it. See [`fire setup`](/cli#fire-setup). |
| `OFFLINE` | 24 | The download could not be started because there is no connection. |
| `HTTP_STATUS` | 24 | The host refused the download. |
| `TIMEOUT` | 24 | The download stopped arriving. |
| `GATED` | 24 | The host gives the file only to an account that was granted access. |
| `CONNECTION_NOT_SECURED` | 24 | The connection to the download's host could not be secured. |
| `SIZE_MISMATCH` | 23 | What arrived is not the size the release pins. |
| `DIGEST_MISMATCH` | 23 | What arrived is not the content the release pins. |
| `HOST_NOT_ALLOWED` | 23 | The download's host is not one the release allows. |
| `REDIRECT_NOT_ALLOWED` | 23 | The download was sent on to a host the release does not allow. |
| `UNPACK_REFUSED` | 23 | Fire could not read the archive, an entry is unsupported or the archive exceeds the setup limits. For `7z`, use unencrypted Copy, LZMA or LZMA2 data with at most one x86 or ARM64 branch filter. |
| `MANIFEST_MISMATCH` | 23 | The program on disk is not the one that was unpacked. |
| `FORMAT_NOT_STATED` | 23 | The release does not state what kind of archive the file is. |
| `RELEASE_NOT_VERIFIED` | 23 | The helper could not verify the knowledge base the action comes from. |
| `FOUND_FILE_CHANGED` | 23 | The file found on this machine is no longer the one the plan saw (its size, times or identity changed, or it is gone), so nothing was stored or downloaded; plan again. |
| `DISK_FULL` | 14 | The volume ran out of space. |
| `WRITE_FAILED` | 14 | A file could not be written. |
| `DEST_EXISTS` | 14 | The destination exists and is not something Fire put there. |
| `EXIT_UNEXPECTED` | 14 | The program ended with another exit code than the recipe expects. |
| `ASSERT_FAILED` | 14 | The program's output is not what the recipe expects. |
| `CHECK_FAILED` | 14 | A check of the recipe did not hold. |
| `WAIT_TIMEOUT` | 14 | What the recipe waits for did not happen in time. |
| `RUN_TIMEOUT` | 14 | The program ran longer than it may. |
| `BENCHMARK_BELOW` | 14 | The benchmark measured less than the recipe expects. |
| `BEFORE_CHANGED` | 14 | What the action would change is no longer what Fire recorded before it. |
| `CONFINEMENT_UNAVAILABLE` | 14 | The step's folder cannot confine its program, so the program was not started. See [Engines kept off the network](/confinement#when-a-step-cannot-be-confined). |
| `LIFECYCLE_NOT_BUILT` | 50 | The service is one this version of Fire does not start itself. |
| `HARDENING_REFUSED` | 50 | The service's program replaces its own files, so it is not started. |
| `ENV_RESERVED` | 50 | The service sets an environment name that changes what a program loads. |
| `PORT_NOT_TAKEN` | 50 | The service never uses the port Fire chooses, so Fire would not know where it listens. |
| `MEMORY_NOT_AVAILABLE` | 50 | The memory the plan claims is more than the machine has free now, or would leave the system less than the plan says has to stay available. Nothing was started. Fire estimates the same model again on what is free: if a placement that fits stays within what you approved, it is started that way; otherwise the run says what would fit and stops, and the next `fire setup` tries the start again. |
| `SPAWN_REFUSED` | 50 | The system would not create the process. |
| `PORT_UNAVAILABLE` | 50 | Every port that was tried was taken by another program. |
| `EXITED_BEFORE_READY` | 50 | The process ended while it was loading. |
| `READY_TIMEOUT` | 50 | The process did not become ready within its time. |
| `PROOF_FAILED` | 50 | The process was ready and did not answer a real request as it should. |
| `NOT_LOOPBACK` | 50 | The process listens on more than the loopback address, so it was ended. |
| `DEVICE_NOT_FOUND` | 50 | The card the plan was made for is not among those the machine lists now. See [Platforms](/platforms#a-machine-with-more-than-one-card). |
| `EXTERNAL_NOT_RUNNING` | 50 | The service was not installed by Fire and does not answer; Fire does not start it. |
| `EXTERNAL_NOT_FIRES` | 50 | The service was not installed by Fire, which never starts, stops, restarts or updates it. |
| `EXTERNAL_NOT_ITS_OWNER` | 50 | What answers on the service's port is not run by the account the install belongs to, so nothing is sent to it. |
| `CANCELLED` | 13 | The run was stopped by you. |
| `UNDO_OUT_OF_ORDER` | 15 | A later run still has effects, so this one is not undone yet. |
| `UNDO_FAILED` | 15 | An effect could not be undone. |
| `UNDO_IRREVERSIBLE` | 15 | An effect cannot be undone, was left as it is, and the plan did not say so before it was approved. One the plan showed as such is reported and is no failure. See [`fire undo`](/cli#fire-undo). |
| `ELEVATION_DECLINED` | 17 | The system asked for an administrator, and the request was declined. |
| `ELEVATION_UNAVAILABLE` | 17 | The action needs an administrator, and the system cannot ask for one here. |

A run that waits for a restart is not a failure and has no reason code: the command exits 12 and the run's state is `WAITING_REBOOT`.

## Why a model was kept out

Every model file of the catalog is either ranked or kept out with one of these, with the figures behind it. See [Models and estimates](/models-and-estimates#which-one).

| Code | Meaning |
|---|---|
| `SLOT_NOT_PLANNED` | The model is for another slot than the one this ranking is for. |
| `STATUS_NOT_OFFERED` | The model's status says it is no longer offered. |
| `NOT_APPLICABLE` | The model's `applies_to` does not hold on this machine, or reads a fact it does not report. |
| `ENGINE_NOT_USABLE` | No engine that loads the file is usable on this machine. |
| `LICENCE_NOT_ENABLED` | The licence carries a restriction you have not switched on. |
| `LICENCE_CLASS_UNKNOWN` | The licences policy has no class for the licence's restriction, or states one this Fire cannot read, so what it requires is not known. |
| `KNOWN_ISSUE` | A known issue of the model applies to this machine. |
| `KNOWN_ISSUE_UNRESOLVED` | The model names a known issue the release does not carry, so it cannot be judged. |
| `BELOW_QUANT_FLOOR` | The quantisation is below the intent's floor for the model's size class. |
| `QUANT_FLOOR_UNRESOLVED` | The intent sets a floor and the catalog does not say enough to compare the file with it. |
| `SIZE_UNKNOWN` | The release has no pin for the file, so its size is not known. |
| `PLANNING_FIELDS_MISSING` | The model entry lacks its context or its layers. |
| `CONTEXT_CACHE_UNKNOWN` | The entry does not say enough to size the context cache. |
| `BUFFERS_UNKNOWN` | The engine's article states buffers that cannot be sized for this model. |
| `MEMORY_BUDGET_UNKNOWN` | The class rules gave no memory budget for this machine. |
| `HEADROOM_NOT_STATED` | The knowledge base states no headroom for the kind of memory involved. |
| `NATIVE_CONTEXT_BELOW_INTENT_MINIMUM` | The model's native context is shorter than the intent's working context. |
| `NATIVE_CONTEXT_BELOW_WORKLOAD_MINIMUM` | The model's native context is shorter than the workload's working context. |
| `TOOLS_REQUIRED` | The workload needs tool calling and the model's entry does not state it. |
| `DOES_NOT_FIT` | It does not fit at the intent's working context, in any placement. |
| `NO_SPEED_PRIOR` | No prior row applies to a device that would hold weights. |
| `BANDWIDTH_UNKNOWN` | The prior that applies needs a bandwidth the probe did not report. |
| `BELOW_SPEED_FLOOR` | The predicted speed is below the intent's floor. |
| `SERVING_NOT_STATED` | The model's entry states no `serving` block, which its slot needs: what it holds beyond its file is not known. |
| `WORKING_SET_UNKNOWN` | A term of the model's working set cannot be sized, or is in a shape this Fire does not read. |

## What a reader of the plan must know

Notes on a candidate that is ranked. None of them keeps a model out.

| Code | Meaning |
|---|---|
| `EXPERIMENTAL` | The model is marked experimental. |
| `BUFFERS_NOT_STATED` | The engine's article states no buffers, so none is planned; the headroom is the only allowance. |
| `BUFFERS_ARE_A_PROPOSAL` | Part of the buffers a plan sets aside is a proposal: no measurement stands behind it. |
| `CONTEXT_BELOW_NATIVE` | Memory holds less than the model's native context. |
| `QUALITY_UNKNOWN` | The model's quality for the task is not known. It is ranked on what is known, and never lower for the missing score. |
| `QUALITY_UNKNOWN_RANKED_LAST` | Under an intent that ranks by quality for the task (Smartest), the model has no score for it: it is ranked after every candidate that has one. |
| `OFFLOAD_DEFERRED` | A candidate that keeps part of the model in main memory beside a card did not clear the intent's margin over the best one that runs whole on the card, or the intent never puts one first. |
| `SPREAD_NOT_STATED` | A prior the speed rests on states no range, so the two ends of the estimate are one number and say nothing about confidence. |
| `PRIOR_IS_A_PROPOSAL` | A prior the speed rests on is a proposal: no measurement stands behind it. |
| `SPEED_CALIBRATED` | The speed was calibrated: measured on this machine, for this engine on these devices, and the prior's figure taken that many times. |
| `SPEED_FLOOR_WITHIN_RANGE` | The low end of the predicted speed is below the intent's floor. |
| `LICENCE_NEEDS_ACCEPTANCE` | The licence needs a notice or your acceptance before the download. |
| `GATED` | The host gives the file only to an account that accepted the publisher's terms. |
| `WORKING_SET_IS_A_PROPOSAL` | Part of the working set a plan sets aside is a proposal: no measurement stands behind it. |
| `RESERVED_BY_OTHER_SLOTS` | The memory this candidate was planned in was reduced by what the plan's other slots hold; the note says how much, and on which device. |
| `NOT_YET_TESTED` | Nobody here has run this file. What is known is the file, its size and its digest from the hub at a commit; that the engine loads it, its chat template, tool calling and its quality are not. |
| `CONTEXT_CACHE_NOT_COUNTED` | The file states no layers, so the plan holds its weights and the engine's fixed buffers and not the cache of its context. |
| `SIZE_CLASS_ASSUMED` | The size class is that of the curated entry nearest in parameter count, because the file states none. |
| `RUNS_ON_PROCESSOR` | The engine's build for this machine runs on the processor, so the model is planned in main memory with the processor's margin and speed entry, although the machine's best device is a card. |
| `OVERHEAD_ROW_UNUSABLE` | The knowledge base's fixed cost per token was not laid on the estimate, because its entry lacks a reference size or its cap is not a share above nought and below one; the estimate is what memory speed alone gives. |

## Why nothing could be ranked

Codes about the ranking as a whole, mostly about a release that lacks something.

| Code | Meaning |
|---|---|
| `NO_CANDIDATES` | The release's catalog has no model for the slot. |
| `INTENTS_POLICY_MISSING` | The release carries no intents policy. |
| `INTENT_NOT_IN_POLICY` | The intents policy defines nothing for the requested intent. |
| `WORKLOAD_NOT_IN_POLICY` | The request names a workload the release does not define. |
| `THRESHOLDS_POLICY_MISSING` | The release carries no thresholds policy. |
| `LICENCES_POLICY_MISSING` | The release carries no licences policy. |
| `POLICY_UNREADABLE` | A policy block, or a row of one, does not fit the schema this Fire reads. A row is left out and the rest of its policy is read. |
| `CLASS_RULES_MISSING` | The release carries no class rules, so no memory budget can be derived. |
| `QUANT_LADDER_MISSING` | The intents policy carries no order of quantisation labels, so no floor can be judged. |
| `PRIOR_UNREADABLE` | A prior row does not fit the shape this Fire reads, or its spread is unusable. It is left out. |
| `TERM_NOT_COMPUTED` | The intents policy weighs a term the estimator does not compute yet. |
| `TERM_NOT_COMPARED` | The intents policy weighs a term that some ranked candidates have no value for, so it took part in no candidate's score. |
| `SLOT_POLICY_NOT_STATED` | The intents policy states no floor, cap or task for this slot under the intent, so its candidates are ranked with none. |
| `ENTRY_UNREADABLE` | A model entry of the release does not fit the schema this Fire reads, so it is in no ranking. It is said in the ranking of its slot, or of every slot when its slot is a word this Fire does not read. |
| `BUILD_UNREADABLE` | A build of a model of this slot does not fit the schema this Fire reads, so it is not offered; the model's other builds are ranked. |

## What the plan's notes say

The `notes:` at the end of a plan are about the plan as a whole, not one model. Their codes are written in lower case, and `fire plan --json` carries them as `notes`.

| Code | Meaning |
|---|---|
| `brain_replaced` | The brain could not be used, so the plan was made from the knowledge base's defaults. |
| `no_recipe_for_engine` | The release carries no recipe for an engine of the plan on this machine, so the plan lists no step for it and cannot be carried out as it stands. |
| `consent_not_known` | The knowledge base does not say whether a download's licence has to be accepted, or whether its host gives it only to an account that accepted the publisher's terms. That is not known; it is never read as "no". |
| `time_not_estimated` | The time the plan would take and the restarts it would need are not estimated yet. |
| `alternate_not_listed` | A recipe declares another variant to switch to if a step fails, and the plan does not list it: a run that switches to it goes back to its review. |
| `residency_policy_missing` | The plan has a slot other than text, and the release states no rule for which slots to keep loaded that holds on this machine: text stays loaded, and every other slot is loaded when a request asks for it. |
| `size_unknown` | The release has no pin for a file, so its size is not known. |
| `no_store_volume` | The probe marked no volume as holding the model store or the state root, so the plan names none. |
| `free_space_unknown` | The model store's volume did not report its free space. |
| `store_volume_read_only` | The model store's volume is read-only. |
| `does_not_fit` | A file is larger than the free space on the model store's volume. |
| `large_download_size_not_stated` | The release states no size from which a download counts as large, so whether one needs that consent cannot be judged. |

The last six come from a download's disk plan, and `fire plan --json` gives them in upper case under that
download's `disk`. Each download there also lists what is not known about it, under `not_known`:

| Code | Meaning |
|---|---|
| `ACCEPTANCE_NOT_STATED` | The pin does not say whether a licence has to be accepted. |
| `GATED_NOT_STATED` | The pin does not say whether the host gives the file only to an account that was granted access. |
| `RESTRICTION_NOT_STATED` | The pin does not say whether its licence restricts use. |
| `LARGE_DOWNLOAD_SIZE_NOT_STATED` | The release states no size from which a download counts as large. |
| `METERED_NOT_KNOWN` | The machine's profile does not say whether the connection is metered. |

## Confinement

What is less than whole about how a program Fire started is kept off the network and kept to its folder. See [Engines kept off the network](/confinement).

| Code | Meaning |
|---|---|
| `NOT_ASKED` | Its writes are not confined: that is not asked of an engine. |
| `NETWORK_NEEDED` | It needs the network — its definition says so, or it fetches what it builds — so it is not kept off it. |
| `NETWORK_NOT_STATED` | Its definition does not say what network it uses. Linux and macOS keep it off; Windows adds no firewall rule for it. |
| `LOOPBACK_BY_PORT` | It talks to itself over the loopback address, which the kernel's rules cannot single out, so its network is not confined (Linux). |
| `LOOPBACK_UNPROVEN` | It talks to itself over the loopback address, and no firewall rule is added until a machine shows that loopback is left alone (Windows). |
| `LANDLOCK_UNAVAILABLE` | The kernel offers no Landlock rules (older than 5.13, or switched off), so nothing is confined (Linux). |
| `LANDLOCK_NO_NETWORK` | The kernel's Landlock has no network rules (older than 6.7), so its network is not confined (Linux). |
| `TCP_ONLY` | Only TCP is confined: UDP and other protocols are not (Linux). |
| `SANDBOX_TOOL_MISSING` | The system's sandbox tool is not on this machine, so nothing is confined (macOS). |
| `FIREWALL_RULE_ABSENT` | No firewall rule of Fire's blocks this program, so its network is not confined (Windows). |
| `FIREWALL_UNKNOWN` | Whether a firewall rule blocks this program could not be read, so it is not counted as confined (Windows). |
| `NETWORK_NOT_ON_THIS_SYSTEM` | This system offers no way to confine it without an administrator. |
| `LOW_FOLDERS` | At low integrity it may still write the low folders the system gives every such program (Windows). |
| `CONTAINER_NETWORK` | It runs in a container on the container runtime's own network, which Fire does not confine (Linux). See [An engine that runs as a container](/confinement#an-engine-that-runs-as-a-container). |

## Why the model endpoint did not serve a request

The `reason` of the error document a request to [the model endpoint](/model-endpoint) is answered with when no
engine answers it, beside its class (`code`) and the class's exit code. Every reason is here, with the HTTP status
it is answered with; [When no engine can serve](/model-endpoint#when-no-engine-can-serve) says what to do for each.

| Code | Status | Meaning |
|---|---|---|
| `LENGTH_REQUIRED` | 400 | The request states no length for its body. |
| `BODY_TOO_LARGE` | 413 | The body is larger than the endpoint reads. |
| `BODY_NOT_JSON` | 400 | The body is not a JSON object. |
| `MODEL_MISSING` | 400 | The body, or the form, names no model. |
| `ROUTE_NOT_SERVED` | 404 | The path is not one this build serves, or the engine does not list it. |
| `MODEL_NOT_CONFIGURED` | 404 | The model named is not set up here. |
| `NOT_CONFIGURED` | 503 | Nothing is set up yet. |
| `NOT_RUNNING` | 503 | The engine is not running and will not start by itself. |
| `STARTING` | 503 | The engine is loading. |
| `RESTARTING` | 503 | The engine ended by itself and is being started again. |
| `DEGRADED` | 503 | The engine ended by itself too often and is not started again. |
| `QUEUE_FULL` | 503 | The engine is busy, and no more requests can wait for it. |
| `UPSTREAM_CLOSED` | 502 | The engine closed the request before it answered. |
| `UPSTREAM_TIMEOUT` | 504 | The engine sent nothing in time. |
| `ADAPTER_NOT_BUILT` | 503 | The release says how this engine is asked in a way this build does not carry out. |
| `ADAPTER_CONFLICT` | 503 | Two places of the release disagree about how this engine is asked. |
| `MODEL_DOES_NOT_SERVE_ROUTE` | 404 | The model is set up, and is of another kind than the route's, or its engine does not serve the route. `param` is `model`. |
| `MEDIA_TYPE_NOT_ALLOWED` | 415 | The route reads a form, and the request's body is not `multipart/form-data` with a boundary. |
| `MULTIPART_INVALID` | 400 | The form cannot be read within the endpoint's bounds. |
| `FIELD_NOT_SUPPORTED` | 400 | The request asks for something the endpoint does not offer on this route; `param` names the field. |
| `TOO_MANY_SESSIONS` | 503 | A realtime model already holds as many sessions as its engine allows. |
| `JOB_NOT_FOUND` | 404 | No job of that id for this key: never made, made with another key, or removed. |
| `JOB_NOT_DONE` | 409 | The job's content is not there: it has not finished, or it ended without one. |
| `MEDIA_FORMAT_NOT_SUPPORTED` | 415 | The file is in a format the endpoint cannot convert for this engine. |
| `MEDIA_NOT_DECODABLE` | 400 | The file is not what its own header says it is. |
| `MEDIA_TOO_LARGE` | 413 | Decoded, the file would be longer or larger than the endpoint converts. |
| `UPSTREAM_INVALID` | 502 | The engine's answer is not in the shape its release says it is. |
| `ADAPTER_INVALID` | 503 | The release says how this engine is asked in a way this build cannot use. |
| `LOADING` | 503 | A model [loaded on demand](/model-endpoint#models-loaded-on-demand) was not ready within the wait for its load; its load goes on. |
| `LOAD_FAILED` | 503 | A model loaded on demand could not be started; the residency view names the start's own code as `start_error`. |
| `NO_ROOM` | 503 | The model cannot be loaded now, because what would have to be unloaded for it is busy. |
| `MEMORY_NOT_AVAILABLE` | 503 | The model cannot be loaded even with every idle model loaded on demand unloaded, or the setup was made before models were loaded on demand and gives no memory to load one in. |

A load asked by hand, with `fire models load` or the local API, is refused with the last four too. The residency
view keeps a model's last refused load as `load_refused`, and `fire status` shows it as `load refused`.

## Why a video job failed

A [video job](/model-endpoint#video-a-job-you-follow) that ended without its video has an `error` that says why,
with one of these.

| Code | Meaning |
|---|---|
| `ENGINE_FAILED` | The engine said the job failed, or refused it. |
| `ENGINE_RESTARTED` | The server ended while the job was queued or running, and its engine with it. |
| `JOB_TIMEOUT` | The engine had not finished when the job's deadline passed. |
| `OUTPUT_TOO_LARGE` | The video was larger than a job may keep; what was written of it is removed. |
| `UPSTREAM_INVALID` | The engine's answer was not in the shape its release says it is. |
| `RESULT_NAME_REFUSED` | The completed job did not give a usable output filename. Fire did not fetch the file. |
| `CANCELLED` | The job was cancelled. |

## Why a model is not serving

`fire status` ends a model's line with `not serving:` and one of these words, and `fire serve --json` and the
local API's status give the same word as the model's `reason`.

| Word | Meaning |
|---|---|
| `ON_DEMAND` | The model is loaded on demand and is not loaded now: the first request for it loads it. This is no fault, and `fire status` says it in words. Under a setup made before models were loaded on demand, which gives no memory to load one in, the model is not served. |
| `NOT_REGISTERED` | The setup names an engine instance that is not registered. |
| `RELEASE_UNREADABLE` | A file of the knowledge base that the engine's start needs could not be read, as when the instance was registered under an earlier release than the one in use. |
| `LAUNCH_FAILED` | Fire's launcher failed for a cause none of the start codes names. |
| `START_FAILED` | The start failed for another cause that has no code of its own. |
| `STARTING`, `RESTARTING`, `NOT_RUNNING`, `DEGRADED` | What [the model endpoint](#why-the-model-endpoint-did-not-serve-a-request) says for a request to it. |

Any other word is the start's own code: one with exit 50 in [Why a setup stopped](#why-a-setup-stopped), or
`MANIFEST_MISMATCH` or `CANCELLED`.
`fire status` exits 52 when a model is `DEGRADED`. It exits 50 when a start failed: for any word but `ON_DEMAND`,
`NOT_REGISTERED` and the model endpoint's four.

## What the residency view notes

`GET /fire/v1/residency` lists, under each engine instance's `notes`, what is less than whole about it.
`fire status --json` carries the same under `server.residency`.

| Code | Meaning |
|---|---|
| `RELEASE_UNOBSERVED` | The model was unloaded, and Fire did not see its card give the memory back: the card's list of processes could not be read, still named the process when the wait ended, or the engine ran in a container. The memory was counted as given back when the process ended. |

## What an alert is about

The local API's status lists under `alerts` what is wrong now, and the dashboard shows each one. Each alert has
one of these codes.

| Code | Meaning |
|---|---|
| `PROFILE_CHANGED` | This machine's hardware is not the one its models were planned for: plan again. |
| `MODEL_NOT_SERVED` | A model that is set up is not served, for a reason other than being loaded on demand. |
| `MODEL_DEGRADED` | An engine instance that serves a model is degraded. |
| `KB_EXPIRED` | The knowledge base in use has expired, and no newer release could be verified. |

## Why the local API refused a request

The `reason` of an error document of [the local API](/local-api#errors), beside its class (`code`) and the class's
number. The class's number is the exit code a command that asks the server ends with.

| Code | Status | Meaning |
|---|---|---|
| `HOST_NOT_ALLOWED` | 403 | The request's `Host` is not the server's own loopback address and port. |
| `ORIGIN_NOT_ALLOWED` | 403 | The request was made by a page of another origin. |
| `MALFORMED_REQUEST` | 400 | The request line or a header cannot be read. |
| `CREDENTIAL_IN_URL` | 400 | The request's address carries something shaped like a credential; treat that credential as exposed. |
| `METHOD_NOT_ALLOWED` | 405 | The path exists and does not answer this method. |
| `QUERY_NOT_ALLOWED` | 400 | The path takes no query parameter. |
| `QUERY_INVALID` | 400 | A query parameter is missing, repeated or unknown, or has a value the path does not take. |
| `MODEL_NOT_IN_CATALOG` | 404 | The release in use holds no model with the id the query names. |
| `BODY_TOO_LARGE` | 413 | The request declares a body larger than the server reads. |
| `HEADERS_TOO_LARGE` | 431 | The request line and headers are larger than the server reads. |
| `VERSION_NOT_SUPPORTED` | 505 | The request is not HTTP/1.0 or HTTP/1.1. |
| `REQUEST_TIMEOUT` | 408 | The request's headers did not arrive in time. |
| `TOO_MANY_CONNECTIONS` | 503 | The server is serving as many connections as it allows. |
| `TOO_MANY_STREAMS` | 503 | The server is serving as many event streams as it allows. |
| `NOT_LOOPBACK` | — | `fire serve`: the settings name a listening address that is not the loopback address. |
| `ADDRESS_IN_USE` | — | `fire serve`: the port is taken. |
| `BIND_FAILED` | — | `fire serve`: the loopback address could not be bound for another reason. |
| `LENGTH_REQUIRED` | 400 | A writing route was sent no `Content-Length`. |
| `MEDIA_TYPE_NOT_ALLOWED` | 415 | A writing route was sent a body that is not `application/json`. |
| `BODY_INVALID` | 400 | The body is not the document the route takes. |
| `IDEMPOTENCY_KEY_REQUIRED` | 400 | A route that creates something was sent no `Idempotency-Key`. |
| `IDEMPOTENCY_KEY_INVALID` | 400 | The `Idempotency-Key` is not 16 to 64 characters of `A-Z a-z 0-9 _ -`, or was sent twice. |
| `IDEMPOTENCY_KEY_REUSED` | 409 | The `Idempotency-Key` was used before for another request. |
| `WORKLOAD_NOT_DEFINED` | 400 | The release in use defines no workload by that id. |
| `DEVICE_REFUSED` | 400 | The saved machine profile has no device by that id that a plan can be made for. |
| `OPERATION_IN_PROGRESS` | 409 | Another long operation, or a run, is being carried out; `holder` names it. |
| `ALREADY_APPROVED` | 409 | The run was approved before, with another digest, grant, consent or restart choice. |
| `RUN_NOT_IN_STATE` | 409 | The run is not in a state that takes this command; read it again. |
| `BRAIN_NOT_READY` | 409 | That brain cannot be used on this machine as it is: below its minimum, or without a key or sign-in it needs. |
| `MODEL_NOT_CONFIGURED` | 404 | No model with that id is set up here: the refusal of the routes that load and unload a model. |

## Why a command could not reach the server

`fire open`, `fire stop` and a command that is [asked of the server](/cli#a-command-beside-the-server) exit 40
(`server_unreachable`) with one of these.

| Code | Meaning |
|---|---|
| `SERVER_NOT_ANSWERING` | No Fire server of this state root answers, or it stopped answering while the command asked it. |
| `NOT_THIS_ROOTS_SERVER` | What answered on the port could not prove that it holds this state root's admin token, so it was sent nothing secret. |

## Why a test has no figure

A benchmark's record in `bench/results.jsonl` gives each test without a figure an `absent` code, and step 8 of
[the setup page](/setup-view) shows it in words.

| Code | Meaning |
|---|---|
| `NO_USAGE` | The engine's answer stated no token count, so there is nothing to divide. Fire counts no token itself. |
| `REQUEST_FAILED` | A request did not come back as an answer of the endpoint. |
| `NO_STREAM` | The answer came in one piece, not as a stream of events, so there is no time between its first byte and its last to divide by. |
| `TOO_SHORT` | The answer was a stream, and its first byte and its last arrived within one millisecond: too short to measure. |
| `NOT_A_REQUEST` | The test is not a request: its figure comes from the start of the engine. |
| `CUT` | A request was still going when the benchmark's bound on a request's time ended it. The sample is kept, marked cut, and no figure is made from it. |
| `TEST_NOT_BUILT` | This build has no client for the test. |
| `NO_DURATION` | The figure is a time over a length of audio, and the length is not known. |
| `NO_INPUT` | The test needs an input the release does not give, such as a recording or a prompt. Nothing was sent. |

## Why a benchmark states no row

A record gives the knowledge base's results a row of this machine, or says with one of these why it cannot.

| Code | Meaning |
|---|---|
| `CONDITION_UNKNOWN` | The row requires a condition the machine could not give, and unknown is never written as `false`. |
| `HARDWARE_NOT_STATED` | The machine the row would be of, or its hardware class, was not stated. |
| `HARDWARE_UNKNOWN` | A fact of the machine the row requires was not known; `fact` names it. |
| `NOTHING_MEASURED` | No test of the profile gave a figure. |

## How a tuning ended

The `status` of a run's `tuning.json`. `fire setup` says it on its `tuning ended` line, and step 8 of the setup page
shows it.

| Code | Meaning |
|---|---|
| `RUNNING` | Configurations are being tried. |
| `DONE` | Every configuration was tried. |
| `BUDGET_ENDED` | The time for the tuning ended: what was finished stands. |
| `STOPPED_NO_GAIN` | A configuration measured gained less than the stop rule asks, so the other values of its setting were not tried. |
| `NO_BUDGET` | No time was stated for a tuning, so nothing was tuned. |
| `NOTHING_TO_TUNE` | The release states no setting that can be tried, so there was nothing to vary. |
| `CANCELLED` | The run was cancelled. |

## Why a setting was not tried

`fire setup` names, when a tuning begins, each setting of the engine's tuning guide it leaves out, with one of
these; and, for a configuration it does not start, `not tried` with `OVER_BUDGET`.

| Code | Meaning |
|---|---|
| `NOT_A_PARAMETER` | The setting is no parameter of the recipe that starts the engine. |
| `NO_PLAN_VALUE` | The plan gives the parameter no value, and it has no default. |
| `VALUE_NOT_KNOWN` | A value or a bound the guide names cannot be worked out on this machine. |
| `KNOB_NOT_DESCRIBED` | The guide orders a setting it does not describe. |
| `NO_RECIPE_REGISTERS` | No recipe of the plan starts an engine for the slot. |
| `NOT_APPLICABLE` | The guide's condition for the setting does not hold on this machine and plan, or cannot be told. |
| `ANSWER_NOT_CHECKED` | The setting may change the model's answers, and the guide states no check of a known answer. |
| `MEMORY_NOT_PLANNED` | What the setting does to memory cannot be weighed for this plan. |
| `KNOB_NOT_UNDERSTOOD` | The guide states something of the setting that this Fire does not read. |
| `OVER_BUDGET` | The configuration would hold more on a device than the plan leaves to spare there: it is not started. |

## Why a calibration was not taken

After a benchmark, `fire setup` says on its `calibration:` line whether the speed, the buffers and the working set
were calibrated from it: `OK`, or one of these.

| Code | Meaning |
|---|---|
| `REQUIREMENT_NOT_HELD` | The profile's requirement of the machine did not hold, or could not be judged: what was measured on a busy machine replaces nothing. |
| `NO_GENERATION_FIGURE` | The record has no generation figure: no count from the engine, or no time. |
| `PRIOR_NOT_KNOWN` | The plan's speed was already calibrated with another calibration, so the prior's own figure cannot be recovered. |
| `NOT_IN_MAIN_MEMORY` | The plan does not place everything in main memory, so the engine's private memory is not all it holds. |
| `NO_PRIVATE_MEMORY` | The start's sample has no private memory with the counter it was read from. |
| `BELOW_PLAN` | The engine held less than its plan states without the terms that are proposals, so nothing can be called its buffers. |
| `OTHER_MACHINE` | The calibration is of another machine. |
| `HOLDS_WORKING_SET` | The plan holds a working set: what the engine held beyond what is known counts as that, not as buffers too. |
| `NO_WORKING_SET` | The plan holds no working set, so there is none to observe. |

## Why a benchmark was not shared

`fire share preview` lists each benchmark that will not be sent, with one of these. See [`fire share`](/cli#fire-share).

| Code | Meaning |
|---|---|
| `NO_ROW` | The record states no row. |
| `REQUIREMENT_NOT_HELD` | The profile's requirement of the machine did not hold, or could not be judged. |
| `ON_BATTERY` | It was measured on battery. |
| `THROTTLED` | It was measured while the processor was slowed for heat. |
| `RELEASE_NOT_STATED` | The record does not state the knowledge-base release it was made under. |
| `MODEL_NOT_PINNED` | The model's file is not a pin of that release with that digest; for a model candidate, named by its file on the hub, not a build of the release's candidates with that digest. |
| `ENGINE_NOT_IN_RELEASE` | The engine or its build is not in that release. |
| `DRAFTING_NOT_IN_ROW` | The engine drafted tokens ahead while it was measured, and a shared row has no field to say so yet. |
| `DEVELOPMENT_TRUST` | That release was accepted at development trust. |
| `BEFORE_CONSENT` | It was recorded before the switch was shown to you, or before it was last turned on. |
| `SWITCH_OFF` | The switch is off. |
| `TOO_OLD` | It is more than 30 days old. |
| `REJECTED_BY_INGEST` | The ingest refused it for good before. |
| `ALREADY_SHARED` | The ingest accepted it before. |
| `FIELD_REFUSED` | A text field would not pass the row's schema; it is refused, never trimmed. |

`fire share send` exits 16 with `SHARING_OFF` (sharing is off) or `SHARING_NOT_SHOWN` (you have not chosen yet).
It exits 27 (`sharing_unavailable`) when the rows could not be handed over now, and they stay queued:

| Code | Meaning |
|---|---|
| `OFFLINE` | The ingest could not be reached. |
| `TIMEOUT` | It did not answer in time. |
| `HTTP_STATUS` | It answered with a status this build does not expect. |
| `CONNECTION_NOT_SECURED` | Its address is not HTTPS, and not a loopback address in a development build. |
| `INGEST_RATE_LIMITED` | It answered `429`: too many requests. |
| `INGEST_UNAVAILABLE` | It answered `503`: it cannot take rows now. |
| `INGEST_NOT_OPEN` | This build knows no ingest that is open yet. |

## What the ingest refused

The answer the stats ingest gives to `fire share send` is kept in `fire share receipts`. It refuses a whole
envelope with one of these, and the rows stay queued:

| Code | Meaning |
|---|---|
| `ENVELOPE_INVALID` | Not JSON, not the envelope's shape, or too many rows. |
| `SCHEMA_UNKNOWN` | A `schema` the ingest does not read. |
| `KB_RELEASE_UNKNOWN` | A knowledge-base release the ingest does not hold. |
| `BODY_TOO_LARGE` | More than the ingest takes. |
| `RATE_LIMITED` | Too many rows from one sender this hour. |
| `UNAVAILABLE` | The ingest cannot take rows now. |

Or it refuses one row for good, and that row is not sent again (`REJECTED_BY_INGEST` above):

| Code | Meaning |
|---|---|
| `ROW_SCHEMA` | The completed row fails the knowledge base's row schema: a bug on one side. |
| `FIELD_REFUSED` | A field is unknown, outside its pattern, or a flag the release does not declare. |
| `ENGINE_UNKNOWN` | The engine or its build is not in the release. |
| `ARTIFACT_UNKNOWN` | The model's file is not a pin of the release, or its digest differs. |
| `CONDITIONS_NOT_HELD` | On battery, throttled, or the profile's requirement did not hold. |
| `DUPLICATE` | The same row was received before. |

## What the catalogue could not read

The catalogue judged for this machine ([the local API](/local-api#the-catalogue-judged-for-this-machine)) lists
what it could not read of the knowledge base's models, with one of these. An entry it cannot read is left out
of every plan.

| Code | Meaning |
|---|---|
| `CATALOG_UNREADABLE` | The release's catalog could not be read at all. |
| `ENTRY_UNREADABLE` | A model entry does not fit the schema this Fire reads. It is left out. |
| `FAMILY_UNREADABLE` | A family article does not fit the schema this Fire reads. |
| `FAMILY_MISSING` | A model names a family the release does not carry. |
| `PIN_MISSING` | A model names a file the release has no pin for. |
| `PIN_NOT_A_MODEL_FILE` | A model names a pin that is not a model file. |
| `FOLDER_PATH_REFUSED` | A build that is a folder of several files is not one Fire lays out: a path that leaves the folder or is of a form Fire refuses, two paths that are one name but for letter case, a path inside another file's, a member of a file Fire does not read, `parts` beside the folder, or a folder that does not name the build's own file exactly once. That build is not offered; every other build and model is read as before. The knowledge base's entry is what needs correcting. |
| `PLANNING_FIELDS_MISSING` | A text model lacks its context or its layers, which the memory planner cannot do without. |
| `BUILD_UNREADABLE` | A build of a model entry does not fit the schema this Fire reads: a format, a trust or a member of its folder in a word of a newer knowledge base, or a shape Fire does not know. That build is not offered; the model's other builds are. |
| `PART_UNREADABLE` | A quality row or a hint of a model entry does not fit the schema this Fire reads. It is left out; the rest of the entry is read. |

## What a disk plan could not work out

Where a model's files would go, and whether they fit, is worked out for each candidate. When it cannot be, the
candidate says why with one of these:

| Code | Meaning |
|---|---|
| `SIZE_UNKNOWN` | The release has no pin for the file, so its size is not known. |
| `NO_STORE_VOLUME` | The probe marked no volume as holding the model store. |
| `FREE_SPACE_UNKNOWN` | The store's volume did not report its free space. |
| `STORE_VOLUME_READ_ONLY` | The store's volume is read-only. |
| `DOES_NOT_FIT` | The file is larger than the free space on the store's volume. |
| `LARGE_DOWNLOAD_SIZE_NOT_STATED` | The knowledge base states no large-download size, so that consent cannot be judged. |

## What the probe warns of

`fire probe` lists these on its `warnings:` line, and `--json` carries each under `warnings`. None of them says a
value is too small or too old: that is the knowledge base's decision. See [The machine probe](/machine-probe).

| Code | Meaning |
|---|---|
| `ON_BATTERY` | The machine is not on mains power. |
| `BATTERY_SAVER_ON` | A battery-saver or low-power mode is on. |
| `THERMAL_THROTTLING` | The system or a driver reports a thermal limit in effect. |
| `DISPLAY_ADAPTER_IGNORED` | An adapter was left out of the list of graphics cards; `ignored_adapters` says which and why. |
| `GPU_DRIVES_DISPLAY` | A graphics card also drives a display, so its free memory is reduced. |
| `PCIE_LINK_BELOW_MAX` | A card's link runs at a lower generation or width than its maximum. |
| `DRIVER_LIBRARY_MISMATCH` | A vendor's user-space library and its kernel module are out of step. |
| `DRIVER_NOT_LOADED` | A vendor's kernel module is not loaded. |
| `HYPERVISOR_PRESENT` | A hypervisor is present. This does not say the machine is virtual. |
| `INSIDE_VM` | The firmware strings identify a virtual machine. |
| `INSIDE_CONTAINER` | Fire runs inside a container. |
| `INSIDE_WSL` | Fire runs inside the Linux subsystem of Windows. |
| `RUNNING_TRANSLATED` | Fire runs under instruction translation, so the processor facts describe the emulated processor. |
| `MEMORY_LIMITED_BY_CGROUP` | A control-group limit is lower than the machine's memory. |
| `MEASURED_BANDWIDTH_BELOW_HALF_THEORETICAL` | The measured memory bandwidth is below half the theoretical figure. |
| `MODEL_STORE_UNREADABLE` | A model store that was to be scanned exists and could not be read. |
| `METERED_NETWORK` | The system reports the connection as metered. |
| `OFFLINE` | There is no route to the network. |
| `DEVICE_ID_NOT_STABLE` | A device id that counts duplicates was used, so it can change between probes. |
| `PROBE_READER_TIMED_OUT` | A reader of facts ran out of its time; the detail names it. |
| `PROBE_BUDGET_EXCEEDED` | The whole probe went over its time. |

## What a hardware class warns of

`fire kb class` prints these under its answer, as `warning <code>: …`. A class with a warning behind it is one to
distrust.

| Code | Meaning |
|---|---|
| `KB_NO_BEST_DEVICE_RULES` | The release has no rules for choosing the best device, so no device is chosen and no class derived. |
| `KB_RULE_FACT_MISSING` | A rule for usable memory reads a fact this machine does not report; the next rule is tried. |
| `KB_NO_MEMORY_RULE` | No rule for usable memory applies to this machine. |
| `KB_NO_TIER` | No tier covers this machine's usable memory. |
| `KB_NO_FAMILY` | No hardware family applies to this machine. |
| `KB_CARD_ROWS_OVERLAP` | Two rows of the card table answer for this machine's card, so no rated memory speed is stated for it. |
| `KB_FORM_FACTOR_UNKNOWN` | The card table names this machine's card and the probe could not tell whether the machine is a laptop; it is taken for none. |

## Why a release of the knowledge base was refused

`fire kb sync` exits 21 (`kb_integrity`) with one of these when it does not take a release, unless the table says
otherwise. See [The knowledge base](/knowledge-base#where-it-comes-from-and-why-it-is-signed).

| Code | Exit | Meaning |
|---|---|---|
| `MANIFEST_UNREADABLE` | 21 | `manifest.json` could not be read. |
| `MANIFEST_INVALID` | 21 | `manifest.json` is not the shape of a manifest. |
| `UNSUPPORTED_SCHEMA` | 21 | The release is written in a schema this Fire does not read. |
| `CHANNEL_MISMATCH` | 21 | The release is for another channel. |
| `POLICY_MISMATCH` | 21 | The manifest records a signature policy that is not this channel's. |
| `SIGNATURE_MISSING` | 21 | There is no signature beside the manifest. |
| `SIGNATURE_MALFORMED` | 21 | The signature file is not in the form Fire reads. |
| `UNKNOWN_KEY` | 21 | Nothing in the signature was signed by a key this Fire trusts. |
| `BAD_SIGNATURE` | 21 | A signature does not verify against the key it names. |
| `TRUSTED_COMMENT_MISMATCH` | 21 | A signature's trusted comment does not name this release. |
| `ROLE_MISMATCH` | 21 | A key trusted in one role signed as another. |
| `SIGNATURE_POLICY_NOT_MET` | 21 | The roles that verified do not satisfy the channel's policy. |
| `EXPIRED` | 21 | The release offered has already expired. |
| `NOT_YET_VALID` | 21 | The release says it was made more than a day in the future. |
| `ROLLBACK` | 21 | The release is older than the last one accepted on the channel. |
| `FIRE_TOO_OLD` | 21 | The release needs a newer Fire. |
| `BUNDLE_MISSING` | 21 | The archive the manifest names is not there. |
| `BUNDLE_HASH_MISMATCH` | 21 | The archive's size or hash is not the one the manifest signed. |
| `UNSAFE_PATH` | 21 | An entry's path could leave the release's folder. |
| `UNSAFE_ENTRY` | 21 | An entry is not a regular file. |
| `DUPLICATE_ENTRY` | 21 | Two entries have the same path. |
| `TOO_LARGE` | 21 | Something is over one of the limits. |
| `ARCHIVE_CORRUPT` | 21 | The archive does not decode. |
| `FILE_MISSING` | 21 | A file the manifest lists is not in the archive. |
| `FILE_HASH_MISMATCH` | 21 | A file's size or hash is not the one the manifest signed. |
| `UNLISTED_FILE` | 21 | The archive holds a file the manifest does not list. |
| `ARTIFACTS_INDEX_MISMATCH` | 21 | The manifest's `artifacts_index` does not match the release's `index/artifacts.json`. |
| `INDEX_MISSING` | 21 | One of the indices a release holds is not in it. |
| `INDEX_INVALID` | 21 | An index does not read as its type. |
| `LATEST_MISMATCH` | 21 | `latest.json` names a manifest other than the one fetched. |
| `LATEST_INVALID` | 21 | `latest.json` could not be read. |
| `SOURCE_NOT_COMPILED` | 21 | The folder given to `--kb-source` is a checkout of the knowledge base, not a compiled bundle. |
| `TRANSPORT_UNAVAILABLE` | 22 | This build has no network transport to fetch a release with; every build made today has one, and `--kb-source` works without it. |
| `NO_TRUSTED_KEYS` | 22 | This build trusts no key for the channel it was built for, so it cannot sync one. See [`fire kb sync`](/cli#fire-kb-sync). |
| `CANDIDATES_NONE` | 20 | The release in use has no model candidates to fetch. |
| `CANDIDATES_NOT_FETCHED` | 20 | The release's model candidates are not on this machine: `fire kb sync --candidates` fetches them. Nothing fetches them by itself. |
| `CANDIDATES_UNREADABLE` | 20 | The release names its model candidates in a form this Fire cannot read. |
| `CANDIDATES_MISMATCH` | 21 | An archive of the model candidates is not the one the release's signed manifest names: its size or its hash differs, or it holds what the manifest does not say. Nothing of it is kept. |

## Why a release of Fire was refused

What `fire update`, `fire install` and the [update document](/updates) say when a release of Fire itself is not
taken. The exit code is 25 (`release_integrity`) unless the table says otherwise.

| Code | Exit | Meaning |
|---|---|---|
| `RELEASE_CHANNEL_MISMATCH` | 25 | the pointer or the release is not Fire's, or not of the channel followed |
| `RELEASE_POINTER_MISMATCH` | 25 | `release.json` is not the document the pointer names, or its payload is not its canonical form |
| `RELEASE_SCHEMA_UNKNOWN` | 25 | a document is too large, does not parse, or is written in a newer form than this build reads |
| `RELEASE_UNSIGNED` | 25 | the release is not signed |
| `RELEASE_KEY_UNTRUSTED` | 25 | it is signed, but by no key this build trusts on that channel |
| `RELEASE_SIGNATURE_INVALID` | 25 | a signature by a trusted key does not hold: the document was changed after it was signed |
| `RELEASE_ROLLBACK` | 25 | the release is older than one this computer already verified on the channel |
| `RELEASE_DOWNGRADE` | 25 | it is not newer than the running Fire, and no downgrade was asked for |
| `BUNDLES_MISMATCH` | 25 | `bundles.json` describes another release |
| `PROGRAM_NOT_IN_RELEASE` | 25 | `fire install`: the program running is not the one the release lists for this computer |
| `MINIMUM_OS` | 7 | the system is older than the release needs |
| `INSTALL_NOT_UPDATABLE` | 7 | a package manager owns this install, or it was copied by hand: it does not update itself |
| `INSTALL_NOT_WRITABLE` | 17 | the install's folder cannot be written with your rights; Fire never asks for an administrator to update itself |
| `UPDATES_MANAGED` | 47 | a controller applies releases on this computer: the routes refuse every token, and `fire update --from` needs the controller's token while the attachment holds updates |
| `LAYOUT_NOT_ALLOWED` | 47 | the release changes how the state root is laid out: `fire update --allow-layout` applies it |
| `PREFLIGHT_FAILED` | 25 | the new release, run once before anything was replaced, did not start, said it is another release, or could not read the state root; nothing changed |
| `SWAP_FAILED` | 1 | a program could not be replaced; what was replaced was put back |
| `UPDATE_ROLLED_BACK` | 18 | the update failed its health check, and the release before it was put back |
| `ROLLBACK_FAILED` | 1 | the update failed its health check, and the release before it did not serve either once it was put back |
| `UPDATE_NOT_ON_PROBATION` | 47 | the commit of an update, or its watchdog, named a release that is not the one on probation |
| `NO_RELEASE_ON_CHANNEL` | 26 | the channel has no release yet |
| `NO_RELEASE_FOR_TARGET` | 26 | the release has no programs for this computer |
| `OFFLINE`, `TIMEOUT`, `HTTP_STATUS`, `CONNECTION_NOT_SECURED` | 26 | the release host could not be reached, or answered with an error |
| `SIZE_MISMATCH`, `DIGEST_MISMATCH` | 23 | a file is not what the release lists |

## Why an attachment was refused

What `fire attach`, `fire detach` and the [attachment's routes](/local-api) say when they cannot do what was asked
(see [Managed by a controller](/managed-mode)).

| Code | Exit | Meaning |
|---|---|---|
| `ALREADY_ATTACHED` | 47 | the machine is attached to a controller already: `fire detach` ends that attachment first |
| `NOT_ATTACHED` | 47 | a change or a rotation was asked for, and the machine is not attached |
| `BODY_INVALID` | 2 | the attachment request does not read, names a field it does not have, or a label or the controller's name is outside its limits (on the local API: 400) |
| `SETTING_MANAGED` | 47 | a setting the attachment holds — the update mode under `updates: managed`, the sharing switch while the policy states `share_results` — is changed through the policy (`fire attach --change`) or given back by `fire detach`, not set directly (on the local API: 409, for every token) |
| `TELEMETRY_NOT_SHARED` | 42 | the controller asked for the metrics or the telemetry feed, and the attachment says `telemetry_to_controller: false` (on the local API: 403) |
| `EXTRA_ADDRESS_REFUSED` | 2 | the extra address is not an address of a private network (10/8, 172.16/12, 192.168/16, 100.64/10, fc00::/7) or a loopback address other than 127.0.0.1, its port is below 1024, or a host name is not a lower-case DNS name (on the local API: 400) |

A controller token that is not the attachment's, or one that has ended, exits 41 (`unauthorised`) with nothing
more said; the local API answers it with the one 401 every refused token gets.

While attached, the extra address the data plane is served on may fail to open; the attachment then says why:

| Code | Meaning |
|---|---|
| `ADDRESS_NOT_HELD` | The machine does not hold the address. |
| `ADDRESS_IN_USE` | Something else listens on the address and port. |
| `TLS_FAILED` | The certificate could not be made from the machine key. |

## Why the service did not do what was asked

`fire service` and `fire install` exit 48 (`service_failed`) with one of these:

| Code | Meaning |
|---|---|
| `SERVICE_MANAGER_UNAVAILABLE` | the account has no service manager to register with — no systemd user manager, no graphical launchd session, or at system scope a machine systemd did not boot (a container); run `fire serve` yourself |
| `SERVICE_REGISTER_FAILED` | the service manager refused the registration, or `fire-launch.exe` is not beside `fire.exe` |
| `SERVICE_START_FAILED` | the service did not start, or its server did not answer within a minute; its log is `logs/serve.log` |
| `SERVICE_STOP_TIMEOUT` | the service was asked to stop and its server still runs |
| `SERVICE_NOT_REGISTERED` | the service is not registered |

`ACCESS_TOO_WIDE` (exit 6, `permission_denied`): a state root for the whole computer lets in someone it should not
— on Linux and macOS its folder grants its group or others a right, is a link, or is owned by an account that is
neither root nor you; on Windows its access list lets in anyone but SYSTEM and the Administrators group, or the
folder, one of Fire's folders above it in `%ProgramData%`, or something another account had put there is not the
administrators'. Every command checks it before it reads anything there.

`SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR` (exit 6, `permission_denied`): `fire install`, `fire uninstall` or a `fire
service` command other than `status` was asked at system scope by a process that is not an administrator. Nothing
was changed — not even the controller's token file. Run it as root, or from a terminal started with "Run as
administrator".

`SYSTEM_SERVICE_PROGRAM_REPLACEABLE` (exit 6, `permission_denied`): `fire install --scope system` or `fire service
install --scope system` was run with a `fire` that an account other than an administrator's could replace, such as the one
in `~/.local/bin`. The service of the whole computer starts that program as root or SYSTEM whenever the computer starts.
Nothing was changed. Place Fire where only an administrator writes (`install.sh --prefix /usr/local`, or `--prefix
/opt/ever-fire` where your account owns `/usr/local`, through `sudo`; `install.ps1 -Scope Machine`) and run the command
again with that `fire`.

`SYSTEM_SERVICE_NOT_BUILT` (exit 7) is retired and not returned: the service for the whole computer is built
(`--scope system`).
