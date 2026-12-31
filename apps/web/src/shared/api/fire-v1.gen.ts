// Generated from crates/fire-server/openapi/fire-v1.json by scripts/generate-api.ts. Do not edit.
// `pnpm generate` writes it again; a test fails when it differs from the document (spec F13, D-F13-3).

/** Why a test has no figure. */
export type Absent = "NO_USAGE" | "REQUEST_FAILED" | "NO_STREAM" | "TOO_SHORT" | "NOT_A_REQUEST" | "CUT" | "TEST_NOT_BUILT" | "NO_DURATION" | "NO_INPUT";

/**
 * One accelerator. Reported from the start; whether it is worth using is a knowledge-base
 * decision.
 */
export type Accelerator = {
  /** Its driver version. */
  driver_version: string | null;
  /** The stable device id. */
  id: DeviceId;
  /** What kind it is. */
  kind: AcceleratorKind;
  /** What the operating system calls it. Display only. */
  name: string | null;
  /** Runtimes found on the machine that could use it, as knowledge-base slugs. */
  runtimes_detected: KbRef[];
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /** Who made it. */
  vendor: CpuVendor;
};

/** What kind of accelerator it is. */
export type AcceleratorKind = "npu" | "other";

/**
 * An act a person may ask of something a document describes — an engine instance, a model, a
 * key — as the server offers it now (spec F01, D-F01-52; spec F12, `AR-F12-F14-12`; spec F14,
 * D-F14-8). A document lists the acts it would accept, in this order; one it does not list is
 * not drawn. The list is closed, and only ever added to.
 */
export type Act = "start" | "stop" | "restart" | "load" | "unload" | "remove" | "revoke";

/** Which token made a change: the admin token's holder or the controller. */
export type ActedBy = "admin" | "controller";

/**
 * Why an action was refused or failed. The list is closed; each code has one sentence and one
 * exit code (spec F04, §3.3 and D-F04-40).
 *
 * The codes of F10's [`StartError`] are members under the same names. Two of those names are
 * used on both sides, and here **one name has one exit code**: `MANIFEST_MISMATCH` is an
 * integrity failure and `CANCELLED` is a cancel, whether the executor or the supervisor found
 * it (spec F04, D-F04-42).
 */
export type ActionCode = "RECIPE_INVALID" | "VARIANT_NONE" | "VARIANT_AMBIGUOUS" | "STEP_KIND_NOT_BUILT" | "SAFETY_CLASS_UNDERSTATED" | "PARAM_UNRESOLVED" | "PARAM_OUT_OF_RANGE" | "PATH_REFUSED" | "ARG_MIXED_TEMPLATE" | "PLAN_FACT_NOT_APPLIED" | "DEVICE_NOT_SELECTABLE" | "CONSENT_MISSING" | "CLASS_NOT_ALLOWED" | "ACTIONS_CHANGED" | "OFFLINE" | "HTTP_STATUS" | "TIMEOUT" | "GATED" | "CONNECTION_NOT_SECURED" | "SIZE_MISMATCH" | "DIGEST_MISMATCH" | "HOST_NOT_ALLOWED" | "REDIRECT_NOT_ALLOWED" | "UNPACK_REFUSED" | "MANIFEST_MISMATCH" | "FORMAT_NOT_STATED" | "DISK_FULL" | "WRITE_FAILED" | "DEST_EXISTS" | "EXIT_UNEXPECTED" | "ASSERT_FAILED" | "CHECK_FAILED" | "WAIT_TIMEOUT" | "RUN_TIMEOUT" | "BENCHMARK_BELOW" | "LIFECYCLE_NOT_BUILT" | "HARDENING_REFUSED" | "ENV_RESERVED" | "PORT_NOT_TAKEN" | "MEMORY_NOT_AVAILABLE" | "SPAWN_REFUSED" | "PORT_UNAVAILABLE" | "EXITED_BEFORE_READY" | "READY_TIMEOUT" | "PROOF_FAILED" | "NOT_LOOPBACK" | "DEVICE_NOT_FOUND" | "EXTERNAL_NOT_RUNNING" | "EXTERNAL_NOT_FIRES" | "EXTERNAL_NOT_ITS_OWNER" | "CANCELLED" | "UNDO_OUT_OF_ORDER" | "UNDO_FAILED" | "UNDO_IRREVERSIBLE" | "ELEVATION_DECLINED" | "ELEVATION_UNAVAILABLE" | "RELEASE_NOT_VERIFIED" | "BEFORE_CHANGED" | "CONFINEMENT_UNAVAILABLE" | "FOUND_FILE_CHANGED";

/**
 * What a person is shown of one action before consent. Derived from the same [`Action`] that
 * will run, by `fire_recipe::preview`; never from a second reading of the recipe.
 */
export type ActionPreview = {
  /** The consent flags it needs. Empty: none. */
  consent: ConsentFlag[];
  /** What it downloads. Empty: nothing. */
  downloads: DownloadFacts[];
  /** The kind it is carried out as. */
  kind: StepKind;
  /** The program it starts. Absent: the action starts no program. */
  launches?: LaunchPreview | null;
  /** Position in the action list, from 1. */
  n: number;
  /** The recipe's note for a person. Absent: the step has none. */
  note?: string | null;
  /** Its safety class. */
  safety: SafetyClass;
  /** The service definition it acts on. Absent: it acts on no service. */
  service?: KbRef | null;
  /** The step the action was resolved from. */
  step: StepRef;
  /** How it is undone. */
  undo: UndoKind;
  /**
   * What it writes: paths relative to the state root, with forward slashes, or a declared
   * configuration path as the article spells it. Empty: it writes no file of its own.
   */
  writes: string[];
};

/**
 * `active.json`: what is configured now. Written atomically when a run publishes; its inverse
 * restores what was there. **The file absent means nothing is set up**; it is never written
 * with an empty list to say so.
 */
export type ActiveConfig = {
  /** When it was published. */
  at: Timestamp;
  /**
   * The memory the plan may use on each device it used, its headroom already taken off: the
   * residency manager's budget (spec F11, D-F11-52). Empty, as in every file published
   * before M6: there is no budget, and nothing is loaded on demand.
   */
  devices?: DeviceBudget[];
  /** The knowledge-base release the run planned against. */
  kb_release: number;
  /** The machine. */
  machine_id: MachineId;
  /**
   * How on-demand models are let go (spec F09, D-F09-100; F11, D-F11-51). Absent: nothing
   * is unloaded for being idle — every file published before M6 reads so.
   */
  residency?: ActiveResidency | null;
  /** The run that published this configuration. */
  run_id: RunId;
  /** Schema major of this document. */
  schema_version: number;
  /** One entry per slot that is set up. */
  slots: ActiveSlot[];
};

/** `active.json`'s `residency`: what the plan's residency rule said of idle models. */
export type ActiveResidency = {
  /**
   * Seconds without a use after which an on-demand model is unloaded. Absent: none is
   * unloaded for being idle.
   */
  idle_unload_s?: number | null;
};

/** One configured slot. */
export type ActiveSlot = {
  /** The model file, by its pin's id. */
  artifact: KbRef;
  /**
   * The context the engine was started with, in tokens. Absent: the slot has no context.
   * Absent is never nought.
   */
  context?: number | null;
  /** The engine. */
  engine: KbRef;
  /**
   * The knobs a tuning of the run varied, each with the value the instance's record holds
   * and the engine is started with: the configuration the tuning kept, or the plan's own
   * when it kept none (spec F06, D-F06-41). Empty: the run tuned nothing, and the engine
   * is started as its plan says.
   */
  knobs?: {
    [name: string]: unknown;
  };
  /** The model, by the knowledge base's id. It is the one name a client sends as `model`. */
  model: KbRef;
  /**
   * Whether the slot's instance is started with the server and kept loaded. `false` is
   * stated and means it is loaded on demand.
   */
  resident: boolean;
  /** How many sequences the engine was started to serve at once. At least 1. */
  sequences: number;
  /** The service **instance** that serves it. Never a definition's slug. */
  service_id: ServiceId;
  /** The slot, as the knowledge base names it. */
  slot: string;
};

/** One alert. */
export type Alert = {
  /** What is wrong. */
  code: AlertCode;
  /** One sentence for a person, in the server's words. */
  sentence: string;
  /** When this server first saw it. */
  since: Timestamp;
  /** What it is about, where it is about one thing. */
  subject?: AlertSubject | null;
};

/** What an alert is about. The list is closed, and only ever added to. */
export type AlertCode = "PROFILE_CHANGED" | "MODEL_DEGRADED" | "MODEL_NOT_SERVED" | "KB_EXPIRED";

/** What an alert is about, by an id another document states. */
export type AlertSubject = {
  /** Its id, as the document that describes it states it. */
  id: string;
  /** What kind of thing: `service` (its `service_id`), `kb` (the release). */
  kind: string;
};

/**
 * A variant of the same recipe that a failed step of the plan may switch to without a new
 * review (spec F04, D-F04-133): a `switch_variant` alternative the recipe declares for that
 * step, resolved when the plan was made with the same values into a list of its own, which
 * the review shows and the approval covers.
 */
export type Alternate = {
  /**
   * What a person is shown of each of its actions, numbered from 1. A run that switches to
   * it numbers them after the plan's last action.
   */
  actions: ActionPreview[];
  /** The SHA-256 of the canonical JSON of its action list, numbered from 1. */
  actions_sha256: Sha256Hex;
  /** The id of the declared alternative. */
  alt: string;
  /** The recipe. */
  recipe: KbRef;
  /** The id of the step of the selected variant whose failure it follows. */
  step: string;
  /** The variant it switches to, of the same recipe. */
  variant: string;
};

/** An alternate of the plan whose actions need a consent flag (spec F04, D-F04-133). */
export type AlternateNeed = {
  /** The numbers of its actions that need the flag, as the alternate numbers them (from 1). */
  actions: number[];
  /** The id of the declared alternative. */
  alt: string;
  /** The alternate's recipe. */
  recipe: KbRef;
  /** The step of the selected variant whose failure it follows. */
  step: string;
};

/** The body of `POST /fire/v1/runs/{run_id}/answers`. */
export type AnswerRequest = {
  /** The option chosen. */
  option: OptionText;
  /** The card the run waits on, as the run names it. */
  question: QuestionName;
};

/** Who approved a plan. */
export type Approval = {
  /** When. */
  at: Timestamp;
  /** The user, or a policy. */
  by: ApprovedBy;
  /**
   * The consent flags given with the approval. A run that is carried on — by a resume hook
   * too, which gives none — has them (spec F09, D-F09-76).
   */
  consent?: ConsentFlag[];
  /**
   * The highest class an action of the run may have, as it was granted (spec F09,
   * D-F09-76). Absent: S2, which is what every approval written before M4 means.
   */
  max_class?: SafetyClass | null;
  /**
   * The policy that approved, when `by` is `policy` (spec F19, D-F19-11): the attachment and
   * its revision. Written only with `by: policy`.
   */
  policy?: ApprovalPolicy | null;
};

/**
 * Which policy approved a plan (spec F19, D-F19-11). Both absent: the person's own settings
 * (`policy.risky_steps: auto` with no attachment).
 */
export type ApprovalPolicy = {
  /** The attachment whose policy approved. */
  attachment_id?: AttachmentId | null;
  /** Its revision at the approval. */
  revision?: number | null;
};

/** The body of `POST /fire/v1/runs/{run_id}/approval`. */
export type ApprovalRequest = {
  /** The digest of the action list the page was shown: the review's `plan.actions_sha256`. */
  actions_sha256: Sha256Hex;
  /** The consents the person gave. An empty list is stated. */
  consent: ConsentFlag[];
  /** Whether a restart the run needs is asked for now. Absent: `later`. */
  reboot: Reboot;
};

/** Who may approve a plan. */
export type ApprovedBy = "user" | "policy";

/** The processor architecture the probe itself runs as. */
export type Arch = "x86_64" | "x86" | "arm64" | "arm" | "other";

/** Whether an article still describes something Fire should offer. */
export type ArticleStatus = "active" | "experimental" | "deprecated" | "superseded";

/** What an article is about. */
export type ArticleType = "engine" | "runtime" | "driver" | "class" | "family" | "model" | "guide" | "tuning" | "fix" | "result" | "brain" | "provider";

/** Where the bytes of an artifact came from. */
export type ArtifactSource = "network" | "development" | "found";

/** Who made a model file. */
export type ArtifactTrust = "vendor" | "maintainer-mirror" | "community";

/**
 * The answer of an attach (D-F19-7): the view, and the controller token unless it went to a
 * file. The only document besides [`ControllerToken`] that holds the token.
 */
export type Attached = {
  /** The attachment as it stands. */
  attachment: AttachmentView;
  /** The controller token, shown this once. Absent when it was written to a file. */
  controller_token?: string | null;
};

/**
 * The body of `POST /fire/v1/attachment/change` (D-F19-7): any of the fields, at least one.
 * Closed.
 */
export type AttachmentChange = {
  /** A new name for the controller. */
  controller?: Controller | null;
  /** The labels: replaces the whole map. */
  labels?: {
    [name: string]: string;
  } | null;
  /** The extra address; `null` closes it. */
  listen_extra?: ListenExtra | null;
  /**
   * The parts given replace those parts; a part given as `null` goes back to the person's
   * setting.
   */
  policy?: PolicyChange | null;
  /** The telemetry switch. */
  telemetry_to_controller?: boolean | null;
};

export type AttachmentId = string;

/**
 * The body of `POST /fire/v1/attachment` and the document of `fire attach --request` and
 * `fire install --attach-request` (D-F19-7, D-F19-20). Closed.
 */
export type AttachmentRequest = {
  /** The controller. */
  controller: Controller;
  /** Its labels. */
  labels?: {
    [name: string]: string;
  };
  /** The extra address of the data plane. */
  listen_extra?: ListenExtra | null;
  /** Its policy. */
  policy?: ControllerPolicy;
  /** Whether the controller may read the metrics and the telemetry. Absent: yes. */
  telemetry_to_controller?: boolean | null;
};

/**
 * The public view of the attachment (D-F19-8): `GET /fire/v1/attachment`, `Status.attachment`
 * and the `attachment` event. Never the token or its digest. Without an attachment only
 * `attached: false` and the policy in force.
 */
export type AttachmentView = {
  /** Whether the machine is attached. */
  attached: boolean;
  /** When it was attached. */
  attached_at?: Timestamp | null;
  /** The attachment. */
  attachment_id?: AttachmentId | null;
  /** When it last changed. */
  changed_at?: Timestamp | null;
  /** Which token made the last change. */
  changed_by?: ActedBy | null;
  /** The controller. */
  controller?: Controller | null;
  /** The controller's own policy, as it states it (the parts it leaves out are absent). */
  controller_policy?: ControllerPolicy | null;
  /** The controller's labels. */
  labels?: {
    [name: string]: string;
  } | null;
  /** The extra address and where its listener stands. */
  listen_extra?: ListenExtraView | null;
  /** The machine. */
  machine_id?: MachineId | null;
  /** The policy in force, each part with its source. */
  policy: EffectivePolicy;
  /** Its revision. */
  revision?: number | null;
  /** Whether the controller may read the metrics and the telemetry. */
  telemetry_to_controller?: boolean | null;
};

/** A group of layers that keep what they have read in the same way. */
export type AttentionGroup = {
  /** The width of one head. */
  head_dim?: number | null;
  /** The number of key and value heads of a layer. */
  kv_heads?: number | null;
  /** How many layers are in the group. */
  layers: number;
  /** For a layer that keeps a fixed state instead of a cache: its size per sequence. */
  state_bytes_per_seq?: number | null;
  /** How the layers of the group attend. */
  type: AttentionKind;
  /** For a sliding-window layer: how many tokens it keeps. */
  window?: number | null;
};

/** How a layer attends, which decides what it costs to keep a context. */
export type AttentionKind = "full" | "linear" | "sliding";

/** `update/available.json`: the newest release verified, and what applies to it (D-F17-45). */
export type AvailableRelease = {
  /** What applies to it here. */
  applies: UpdateApplies;
  /** The channel it is on. */
  channel: Channel;
  /** When it was verified. */
  checked_at: Timestamp;
  /** The layout it writes. */
  layout_version: number;
  /** Why, when it is a notice or refused: a reason code of spec F17 §9.6. */
  reason?: string | null;
  /** Schema major of this document. */
  schema_version: number;
  /** Its sequence. */
  sequence: number;
  /** How its documents were trusted. */
  trust: ReleaseTrust;
  /** Its version. */
  version: string;
};

/** A way of running a model on a device, as the knowledge base names them. */
export type Backend = "cpu" | "cuda12" | "cuda13" | "ollama-cuda" | "rocm" | "vulkan" | "sycl" | "metal" | "directml" | "openvino";

/** Whether a backend can be used on a device. */
export type BackendStatus = "ok" | "blocked" | "missing" | "not_applicable" | "unknown";

/** One benchmark of one instance, as it was measured. */
export type BenchRecord = {
  /** When the benchmark ended. */
  at: Timestamp;
  /**
   * How the engine was started to draft tokens while this was measured (spec F06,
   * D-F06-114). Absent: the knowledge base does not say, or the record was written before it
   * could be; it is never read as "nothing was drafted".
   */
  drafting?: Drafting | null;
  /**
   * The knowledge-base release the benchmark was made under, and how it was trusted (spec
   * F18, D-F18-11, `AR-F06-41`): what decides whether its row may be shared. Absent: a
   * record written before M7, which is never shared.
   */
  kb?: RecordKb | null;
  /** What the machine was doing over the benchmark's own window, whole. */
  load: LoadSample;
  /**
   * The installation that measured this benchmark, even outside a run. Absent only in
   * older records, which belong to the local machine (F20, PAIR-2). Never shared.
   */
  machine_id?: MachineId | null;
  /** Why no row is stated. Absent when one is. */
  no_row?: NoRow | null;
  /** The benchmark profile of the release, by its id. */
  profile: string;
  /**
   * The record's own id: `rec_` and a fresh identifier. A calibration names the records it
   * rests on by it.
   */
  record_id: string;
  /** Whether what the profile requires of the machine held while this was measured. */
  require: Requirement;
  /**
   * The row of the knowledge base's signed shape. Absent: none can be stated, and
   * `no_row` says why.
   */
  row?: ResultRow | null;
  /** The run it was measured in. Absent: it was not measured inside a run. */
  run_id?: RunId | null;
  /** Schema major of this record. */
  schema_version: number;
  /** The instance that was measured. */
  service_id: ServiceId;
  /**
   * Every test of the profile, in the profile's order: what was asked, and what the
   * client measured, the engine counted and the server timed for each repetition.
   */
  tests: TestRecord[];
};

/**
 * `GET /fire/v1/benchmarks` (`AR-F12-F14-7`): the newest 500 records of
 * `bench/results.jsonl`, in the order written, each line as stored.
 */
export type Benchmarks = {
  /** The records, oldest first. */
  records: BenchRecord[];
  /** How many records the file holds. */
  total: number;
};

/** One backend the rules consider blocked. */
export type BlockedBackend = {
  /** The backend, as the rules name it. */
  backend: string;
  /** The recipe that would fix it. */
  fix?: string | null;
  /** Why, as a code the rules define. */
  reason: string;
};

/** The body of `POST /fire/v1/brain/selection`. */
export type BrainChoice = {
  /** The knowledge base's id of the brain, where it has one. */
  id?: BrainId | null;
  /** Which of the four kinds. */
  kind: BrainKind;
};

export type BrainId = string;

/** Which of the four kinds a brain is. */
export type BrainKind = "local" | "ever" | "byok" | "none";

/** The document of `GET /fire/v1/brain` and of `fire brain list --json`. */
export type BrainList = {
  /**
   * The brains this machine is below the minimum of. Absent when there is none, which is
   * also what a machine nothing could be checked on looks like: an unchecked minimum is not
   * a failed one.
   */
  below_minimum?: string[];
  /** The brains, in the order the knowledge base lists them. */
  brains: BrainRow[];
  /**
   * The brain a person chose, as the settings store it (D-F12-96). Absent while they store
   * none: Fire then plans with no brain until one is chosen.
   */
  selected?: BrainSelection | null;
  /** Where the catalogue was read from, in words. */
  source: string;
};

/** What choosing a brain needs that a person must give (D-F12-86). */
export type BrainNeed = "sign_in" | "terminal";

/** One brain the knowledge base offers, as a card shows it. */
export type BrainRow = {
  /**
   * The kind a choice of it is, as `POST /fire/v1/brain/selection` and `fire brain set` take
   * it (D-F12-86). Absent for a word of the knowledge base this Fire does not map.
   */
  choice?: BrainKind | null;
  /** With `needs: terminal`, the command that chooses it. */
  command?: string | null;
  /** Whether the licence allows commercial use. */
  commercial: boolean;
  /** Whether Fire's evaluation recorded a result for it. */
  evaluated: boolean;
  /** The knowledge base's identifier. */
  id: string;
  /** The knowledge base's own word for what it is. */
  kind: string;
  /** Its licence, in words. */
  licence: string;
  /** What it needs and what it limits, in words. */
  limits?: string | null;
  /** Whether this machine meets that minimum. Absent when it could not be checked. */
  meets_minimum?: boolean | null;
  /** What a machine must be for it to be offered, as the catalogue's own sentence. */
  minimum?: string | null;
  /**
   * The same minimum as its terms, every one of which must hold. Absent when there is no
   * minimum, and when any part of it is one this version of Fire cannot judge: a list that
   * left a part out would read as a smaller minimum than the catalogue states.
   */
  minimum_terms?: MinimumTerm[] | null;
  /** What choosing it needs that a person must give. Absent: nothing. */
  needs?: BrainNeed | null;
  /** Its name for a person. */
  title: string;
};

/** Which brain was chosen, and what it needs to be opened again. */
export type BrainSelection = {
  /** The address, for an OpenAI-compatible endpoint the user names. */
  base_url?: string | null;
  /** The knowledge base's identifier for the brain, where it has one. */
  brain_id?: string | null;
  /** The **name** the key is stored under in the secret store. Never the key. */
  key_ref?: string | null;
  /** Which of the four kinds. */
  kind: BrainKind;
  /** The model. */
  model?: string | null;
  /** The provider, for a brain the user brings a key for. */
  provider?: string | null;
};

/** Which brain made the plan, and how much it was asked. */
export type BrainUse = {
  /** How many calls the run made. */
  calls: number;
  /** Which of the four kinds the run was started with. */
  kind: BrainKind;
  /** Whether what a call carries leaves the machine with this kind of brain. */
  leaves_machine: boolean;
  /** Its model, when it has one. */
  model?: string | null;
  /**
   * Why the run went on without it, when it did. The plan was then made from the knowledge
   * base's defaults.
   */
  replaced?: string | null;
};

/** What a buffer term rests on. */
export type BufferBasis = "published" | "proposal" | "measured";

/** What an engine was seen to hold beyond what a plan states of it, for one engine and backend. */
export type BufferCalibration = {
  /** The backend. Absent: the candidate stated none. */
  backend?: Backend | null;
  /**
   * What replaces the proposal terms of the engine's buffers, in bytes: the largest of the
   * observations, because what was needed once is needed.
   */
  bytes: number;
  /** The engine. */
  engine: KbRef;
  /** Every observation, oldest first. At least one. */
  observations: BufferObservation[];
};

/**
 * One term of an engine's buffers as it was planned: how much, and where the number came from.
 *
 * The planner adds the terms together on the best device. Each is kept apart here so that a
 * reader can see which part of the sum the engine's own documentation states and which part is
 * a proposal, the same way a speed carries the prior it rests on.
 */
export type BufferEvidence = {
  /** What the term rests on. */
  basis: BufferBasis;
  /** The term for this model, in bytes. */
  bytes: number;
  /** The engine article that states the term. */
  engine: KbRef;
  /** What the knowledge base says of the term. */
  note?: string | null;
  /** The term's id in that article. */
  term: string;
};

/** One load's observed buffers, or working set. */
export type BufferObservation = {
  /**
   * The engine's private memory less everything its plan states other than the proposal
   * terms, in bytes.
   */
  bytes: number;
  /** The record of `bench/results.jsonl` the load was measured with. */
  record_id: string;
  /** The system counter the private memory was read from. */
  source: string;
};

/**
 * A build's known problem with one engine: the fix article that says why that engine's pinned
 * build cannot read the file (D-F06-99).
 */
export type BuildIssue = {
  /** The engine, `engine.<slug>`: one of the build's `engines`. */
  engine: string;
  /** The fix article, `fix.<slug>`. */
  fix: string;
  [name: string]: unknown;
};

/** The calibration of one machine. */
export type Calibration = {
  /** Buffers, one entry per engine and backend. */
  buffers: BufferCalibration[];
  /**
   * The machine it is of: its profile's `profile_hash`. A calibration is read only for the
   * machine it is of.
   */
  fingerprint: string;
  /** Schema major of this document. */
  schema_version: number;
  /** Speeds, one entry per engine, backend and set of devices. */
  speeds: SpeedCalibration[];
  /** When it was last changed. */
  updated: Timestamp;
  /**
   * Working sets, one entry per engine, backend and model (spec F06, D-F06-72). Empty: none
   * was observed, and the document is written as it was before there could be.
   */
  working_sets?: WorkingSetCalibration[];
};

/** One thing that could fill a slot: a model file on an engine. */
export type Candidate = {
  /** The model file. */
  artifact: KbRef;
  /** The backend the engine would run on, when the request states one for it. */
  backend?: Backend | null;
  /** Bits per weight. */
  bpw?: number | null;
  /** The engine that would load the file. */
  engine: KbRef;
  /** The model's family. */
  family: KbRef;
  /** The file's format. */
  format: KbModelFormat;
  /** The model. */
  model: KbRef;
  /** The quantisation's name. */
  quant?: string | null;
  /** The model's size class. */
  size_class: SizeClass;
  /** The slot. */
  slot: Slot;
  /** Who made the file. */
  trust: ArtifactTrust;
  /** The file's size, from its pin. Absent when the release has no pin for it. */
  weights_bytes?: number | null;
};

/** Layer facts of a candidate without `like`, from its base model's published configuration. */
export type CandidateArch = {
  /** The width of a head. */
  head_dim?: number | null;
  /** The heads of its cache. */
  kv_heads?: number | null;
  /** How many layers it has. */
  layers: number;
  /** The size of its vocabulary. */
  vocab?: number | null;
};

/** One build of a candidate: a single file that holds tensors and no code. */
export type CandidateBuild = {
  /** The file's size, as the hub publishes it. */
  bytes: number;
  /** The file's path in the repository. */
  file: string;
  /**
   * The build is a folder: every file of it, in the paths' byte order, each with its size
   * and SHA-256, the build's own `file` among them exactly once with the same size and
   * digest (spec F01, D-F01-61; the knowledge base's K17, D-K17-2). Empty: one file — which
   * the tier says by leaving `folder` out: a stated `folder: []` is no line of the schema, and
   * does not read.
   */
  folder?: CandidateFolderFile[];
  /** The file's format. */
  format: KbModelFormat;
  /** The quantisation label the file's name states: its uploader's claim. */
  quant: string;
  /** The file's SHA-256, as the hub's large-file record publishes it. */
  sha256: Sha256Hex;
};

/** One file of a folder build, as the tier states it. */
export type CandidateFolderFile = {
  /** Its size. */
  bytes: number;
  /** Where it lies in the folder, relative to it: the form `folder_path` states. */
  path: string;
  /** Its SHA-256. */
  sha256: Sha256Hex;
};

export type CandidateGated = false | "auto" | "manual";

/**
 * The licence of a candidate: the tag on the repository, as its uploader set it, and the terms
 * the knowledge base's table gives — the stricter of the tag's and the model's own, where the
 * model's own is known.
 */
export type CandidateLicence = {
  /**
   * Present when the terms are not the tag's own but the stricter licence of the model the
   * candidate points to, and says what pointed there.
   */
  by?: LicenceBy | null;
  /** Its class in the licences policy. */
  class: LicenceClass;
  /** Whether commercial use is allowed. */
  commercial: Commercial;
  /** The licence of the model the candidate points to, where that is known. */
  model_licence?: string | null;
  /** With the tag `other`: the licence the repository's card names. */
  name?: string | null;
  /** What it restricts, by the name of its class; `none` only for a permissive one. */
  restricted: Restriction;
  /**
   * What the licence restricts, in the knowledge base's own words. Absent on a permissive
   * one.
   */
  says?: string | null;
  /** The licence the terms are those of, as an SPDX expression. */
  spdx: string;
  /** The hub's licence tag on the repository. On a conversion it is the converter's. */
  tag: string;
};

/** One line of `candidates/hub/<xx>.jsonl`: one hub repository at one commit. */
export type CandidateLine = {
  /**
   * Layer facts from the base model's published configuration. Reserved by the schema: the
   * first generator writes none.
   */
  arch?: CandidateArch | null;
  /** The architecture name the file's own metadata declares, as the hub reports it. */
  architecture?: string | null;
  /** The repository this one says it was made from, when it names exactly one. */
  base?: string | null;
  /** The builds, best label first, one per label. */
  builds: CandidateBuild[];
  /** The native context, in tokens, the file's metadata declares. */
  context?: number | null;
  /** Whether, and how, the hub gates the repository. */
  gated: CandidateGated;
  /** The licence its uploader tagged, and what the knowledge base's table makes of it. */
  licence: CandidateLicence;
  /**
   * The curated model entry whose repository is `base`, or is `repo` itself. Exact or
   * absent: its layers, parameter split and family then apply.
   */
  like?: string | null;
  /** The parameter count the hub reports from the file's metadata. */
  params?: number | null;
  /**
   * A coarse order for a list, 0 to 9: how often it was downloaded, on a logarithmic scale,
   * on the day the listing was read. Never a score of quality.
   */
  popularity: number;
  /** The hub repository, `owner/name`, in the hub's own spelling. */
  repo: string;
  /** The full commit id the repository's files were read at. */
  revision: string;
  /** The slot the model serves. */
  slot: Slot;
};

/** What a model or a family can do beyond producing text. */
export type Capabilities = {
  /** Whether it reads sound. */
  audio?: boolean | null;
  /** Whether it reasons before it answers, and whether that can be switched. */
  reasoning?: Reasoning | null;
  /** Whether it can be held to a schema. */
  structured_output?: boolean | null;
  /** Whether it calls tools. */
  tools?: boolean | null;
  /** Whether it reads images. */
  vision?: boolean | null;
};

/** A question put to the user. */
export type Card = {
  /** The question's identifier. */
  id: string;
  kind: "prepared";
  /** The answers offered. */
  options: CardOption[];
  /** The question, as the knowledge base words it. */
  text: string;
} | {
  kind: "free";
  /** The answers the brain offered, as text. */
  options: string[];
  /** The question. */
  text: string;
} | {
  /** Every candidate of the slot, best first. */
  candidates: PickOption[];
  kind: "pick";
  /** The slot. */
  slot: string;
};

/** One answer a prepared question offers. */
export type CardOption = {
  /** The option's identifier, as the knowledge base declares it. */
  id: string;
  /** What a person reads. */
  label: string;
};

/** The catalog of one knowledge-base release. */
export type Catalog = {
  /** Every model entry that could be read, in the order the release lists them (sorted by id). */
  entries: CatalogEntry[];
  /**
   * What could not be read, or did not join. An entry named here with
   * [`CatalogProblemCode::EntryUnreadable`] is not in `entries` at all.
   */
  problems: CatalogProblem[];
};

/** One file of a model: what the entry says about it, and what its pin says. */
export type CatalogArtifact = {
  /** The pin's id. */
  artifact: KbRef;
  /** Bits per weight. */
  bpw?: number | null;
  /**
   * The file's size, from the pin. Absent when the release has no pin for it — and then the
   * file can be neither planned nor fetched.
   */
  bytes?: number | null;
  /** The engines that load it. */
  engines: KbRef[];
  /**
   * The build's folder: every file of it, by its path, each with its pin's size and digest
   * (spec F05, D-F05-34). Then `bytes` is the sum of them, and the build is handed to an
   * engine as the folder the store lays out, never as one file. Empty: the build is one
   * file, or its folder was refused and a problem says why. Never stated with `parts`.
   */
  folder?: CatalogFolderFile[];
  /** The file format. */
  format: KbModelFormat;
  /**
   * Whether the host hands the file only to an account that accepted the publisher's terms,
   * from the pin.
   */
  gated?: boolean | null;
  /**
   * The other files the model is loaded from beside this one — a text encoder, a decoder, a
   * speech codec — each with its pin's size (the knowledge base's `parts`, its R-K07-4; spec
   * F06, D-F06-77). Empty: the model is this one file, as every file before M6.
   */
  parts?: CatalogPart[];
  /** The quantisation's name. */
  quant?: string | null;
  /** Whether the user has to accept a licence before the download, from the pin. */
  requires_acceptance?: boolean | null;
  /** What the pin says the licence restricts. */
  restricted?: Restriction | null;
  /** The file's SHA-256, from the pin. */
  sha256?: string | null;
  /** Who made the file. */
  trust: ArtifactTrust;
  /**
   * For a build of a model nobody has run, that a person took: where it is from on the hub,
   * and its licence as the tier states it (spec F12, D-F12-144). Absent for every curated
   * file, and wherever the catalogue is read without the release's tier block: the planner's
   * own reading leaves it out, and a document fills it in.
   */
  untested?: Untested | null;
};

/** One model with its files resolved against the artifact pins. */
export type CatalogEntry = {
  /** The model's files, in the entry's order, each with what its pin says. */
  artifacts: CatalogArtifact[];
  /** The licence class of the model's family, when the release carries the family. */
  licence_class?: LicenceClass | null;
  /** The entry, exactly as the knowledge base wrote it. */
  model: ModelEntry;
};

/** One file of a build that is a folder, as its pin states it (spec F05, D-F05-34). */
export type CatalogFolderFile = {
  /** The file's pin. */
  artifact: KbRef;
  /** Its size, from the pin. */
  bytes: number;
  /**
   * Where the file lies in the folder, relative to it, with forward slashes: held to the
   * form of D-F05-34 before the catalog lists it.
   */
  path: string;
  /** Its SHA-256, from the pin. */
  sha256: string;
};

/** One part of a model's files, as its pin states it (spec F06, D-F06-77). */
export type CatalogPart = {
  /** The part's pin. */
  artifact: KbRef;
  /**
   * Its size, from the pin. Absent when the release has no pin for it — and then the model
   * can be neither planned nor fetched.
   */
  bytes?: number | null;
  /** What the part is to the model, as the entry names it (`text-encoder`, `vae`, `mmproj`). */
  role: string;
};

/** Something in the catalog that could not be read, or did not join. */
export type CatalogProblem = {
  /** What is wrong, as a stable code. */
  code: CatalogProblemCode;
  /** What is wrong, in a sentence. */
  detail: string;
  /**
   * The slot of the model it is about, where the entry names one this Fire reads (spec F03,
   * D-F03-63): the ranking of that slot says it. Absent: it is about no model, or about an
   * entry whose slot is no word this Fire reads, which every slot's ranking says.
   */
  slot?: Slot | null;
  /** The id of the entry, family or artifact it is about. */
  subject: string;
};

/** What can be wrong with a catalog entry. */
export type CatalogProblemCode = "CATALOG_UNREADABLE" | "ENTRY_UNREADABLE" | "FAMILY_UNREADABLE" | "FAMILY_MISSING" | "PIN_MISSING" | "PIN_NOT_A_MODEL_FILE" | "FOLDER_PATH_REFUSED" | "PLANNING_FIELDS_MISSING" | "BUILD_UNREADABLE" | "PART_UNREADABLE";

/** A release channel of Fire itself and of the knowledge base. */
export type Channel = "stable" | "beta" | "edge";

/** Who made a choice. */
export type ChosenBy = "brain" | "default" | "user";

/** One part of what the plan says an instance will hold. */
export type ClaimedMemory = {
  /** How much, in bytes. */
  bytes: number;
  /** The device: `ram`, or a stable device id of the machine profile. */
  device: string;
  /**
   * What has to stay available beside it when an instance is started (spec F10, D-F10-141).
   * Absent: the plan's budget did not come from the memory that was available, and a start
   * compares the claim with what is available and nothing more.
   */
  floor?: MemoryFloor | null;
  /** The kind of memory on that device. */
  pool: MemoryPool;
};

/**
 * A provider whose rented machines the firmware strings identify.
 *
 * Read from the machine's own firmware, never from a metadata service: those endpoints can hand
 * out credentials and identity, and the probe does not call them (spec F02, D-F02-10).
 */
export type CloudProvider = "aws" | "azure" | "gcp" | "oracle_cloud" | "hetzner" | "digital_ocean" | "scaleway" | "other";

/**
 * Whether Windows will start a program its publisher did not sign (spec F02, D-F02-79). Each
 * member is left out when it was not read, with an entry in `unknown[]`.
 */
export type CodeIntegrity = {
  /** The Smart App Control setting, on a Windows that has one. */
  smart_app_control?: SmartAppControl | null;
  /** The system's code-integrity options for programs. */
  user_mode?: UserModeIntegrity | null;
};

/** Whether a licence allows commercial use. */
export type Commercial = "yes" | "no" | "limited";

/** How a fact is compared with a value. */
export type Comparison = "equals" | "at_least" | "at_most";

/** Who may open a compute context on an NVIDIA device (spec F02, D-F02-51). */
export type ComputeMode = "default" | "exclusive_thread" | "exclusive_process" | "prohibited";

/** A named value the evaluator computes from its context instead of a literal. */
export type Computed = {
  /** The candidate variant's total download size times this factor. */
  artifacts_total: number;
};

/** How much a fact can be trusted. */
export type Confidence = "high" | "medium" | "low";

/** What is less than whole about a confinement, said. The list is closed (spec F10, D-F10-70). */
export type ConfineNote = "NOT_ASKED" | "NETWORK_NEEDED" | "NETWORK_NOT_STATED" | "LOOPBACK_BY_PORT" | "LOOPBACK_UNPROVEN" | "LANDLOCK_UNAVAILABLE" | "LANDLOCK_NO_NETWORK" | "TCP_ONLY" | "SANDBOX_TOOL_MISSING" | "FIREWALL_RULE_ABSENT" | "FIREWALL_UNKNOWN" | "NETWORK_NOT_ON_THIS_SYSTEM" | "LOW_FOLDERS" | "CONTAINER_NETWORK";

/** How one process is confined, as the launcher applied it (spec F10, D-F10-70). */
export type Confinement = {
  /**
   * The Landlock version the kernel reported (Linux). Absent: not Linux, or not read.
   * Nought: the kernel offers none.
   */
  landlock_abi?: number | null;
  /** What keeps it off the network. */
  network: Sandbox;
  /** What is less than whole, each said. Empty: nothing is. */
  notes?: ConfineNote[];
  /** What keeps its writes in place. */
  writes: Sandbox;
};

/** Something the user must agree to before a variant may run. */
export type ConsentFlag = "licence" | "large_download" | "metered_network" | "restricted_licence" | "untested_model";

/**
 * One consent flag an approval of the plan needs, with every action that needs it (spec F09,
 * D-F09-114; F12's `AR-F09-26`).
 */
export type ConsentNeed = {
  /**
   * The actions of the plan's list that need it, by their number, in order. Empty: only an
   * alternate needs it.
   */
  actions: number[];
  /** The alternates the plan lists whose actions need it. */
  alternates?: AlternateNeed[];
  /** The flag. */
  flag: ConsentFlag;
};

/** Containers, from inside one. */
export type ContainerFacts = {
  /**
   * The vendors whose cards an installed runtime has a registered way to hand to a container
   * (spec F02, D-F02-74; the knowledge base's `KR-FREQ-11`). Linux only. `null`: a place
   * could not be read, or the system runs no container for Fire; `[]`: a runtime is there and
   * no way was found. It says nothing of a card's driver.
   */
  gpu_vendors?: GpuVendor[] | null;
  /** Whether this process is inside a container. */
  inside: boolean;
  /**
   * The container runtimes the machine has, by kind (spec F02, D-F02-55): `docker`,
   * `podman`. Never a path. `null`: a place could not be read; `[]`: none is there.
   */
  installed?: ContainerRuntime[] | null;
  /** Which runtime, where it is recognised. */
  runtime: ContainerRuntime | null;
};

/** A container runtime the probe can tell it is inside. */
export type ContainerRuntime = "docker" | "podman" | "containerd" | "kubernetes" | "other";

/** The controller as the attachment names it. Shown to the person, never interpreted. */
export type Controller = {
  /** 1 to 64 printable characters. */
  name: string;
};

/** The controller's policy (D-F19-4). Each part absent means "the person's setting applies". */
export type ControllerPolicy = {
  /** The licences the controller accepts on the operator's behalf (D-F19-13). */
  licences?: LicencePolicy | null;
  /** Restarts: asked for, made by Fire, or left to the controller (D-F19-16, D-F19-17). */
  reboot?: RebootPolicy | null;
  /** Steps of class S3 and S4: asked for, or approved by the policy (D-F19-11). */
  risky_steps?: RiskySteps | null;
  /** Whether anonymous results are shared while attached (D-F19-25). */
  share_results?: boolean | null;
  /** Who applies a release of Fire (D-F19-18). */
  updates?: UpdatesPolicy | null;
};

/** The answer of a rotation (D-F19-7): the new controller token, shown this once. */
export type ControllerToken = {
  /** The new token; the old one ended with this answer. */
  controller_token: string;
};

/** Cache sizes, which is what the bandwidth measurement sizes its buffers from. */
export type CpuCache = {
  /** Second-level cache, summed over the cores that have one. */
  l2_bytes: number | null;
  /** Last-level cache. */
  l3_bytes: number | null;
};

/**
 * Core counts. `performance` and `efficiency` are the operating system's own split, not a guess
 * from the model string (spec F02, D-F02-18).
 */
export type CpuCores = {
  /** Cores of every slower kind, summed. */
  efficiency: number | null;
  /** Logical processors, which is what a thread count is set from. */
  logical: number;
  /** Cores of the fastest kind the operating system reports. */
  performance: number | null;
  /** Physical cores of every kind. */
  physical: number | null;
  /** Whether more than one thread shares a core. */
  smt: boolean | null;
};

/** The processor. */
export type CpuFacts = {
  /** The caches. */
  cache: CpuCache;
  /** The core counts. */
  cores: CpuCores;
  /**
   * Whether the processor the probe sees is emulated or translated. When this is `true`, every
   * field of `isa` describes the emulation and not the silicon.
   */
  emulated: boolean | null;
  /** The instruction sets. */
  isa: CpuIsa;
  /** Its own name for itself. Display only. */
  model: string | null;
  /** How many memory nodes the machine presents. */
  numa_nodes: number | null;
  /** How many sockets. */
  sockets: number | null;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /** Who made it. */
  vendor: CpuVendor;
};

/**
 * Instruction sets that decide which engine build and which thread count the knowledge base
 * chooses.
 *
 * Every field is a three-state value on purpose: `None` means the platform's query could not
 * answer, and a `false` there would make the knowledge base install a slower build
 * (spec F02, D-F02-19).
 */
export type CpuIsa = {
  /** x86: brain-float matrix multiply. */
  amx_bf16: boolean | null;
  /** x86: 8-bit integer matrix multiply. */
  amx_int8: boolean | null;
  /** x86: the matrix extension's tile configuration. */
  amx_tile: boolean | null;
  /** x86: 256-bit integer and floating-point vectors. */
  avx2: boolean | null;
  /** x86: 512-bit brain-float instructions. */
  avx512bf16: boolean | null;
  /** x86: 512-bit byte and word instructions. */
  avx512bw: boolean | null;
  /** x86: the 512-bit foundation. */
  avx512f: boolean | null;
  /** x86: 512-bit half-precision instructions. */
  avx512fp16: boolean | null;
  /** x86: 512-bit vector length extensions. */
  avx512vl: boolean | null;
  /** x86: 512-bit neural-network instructions. */
  avx512vnni: boolean | null;
  /** x86: 256-bit neural-network instructions, on hybrid parts that fuse off the 512-bit set. */
  avx_vnni: boolean | null;
  /** ARM: brain-float. */
  bf16: boolean | null;
  /**
   * x86: the second bit-manipulation set, which some engine builds are compiled for beside
   * AVX2 (spec F02, D-F02-75; the knowledge base's `R-K11-5`). Left out of the document when
   * not read, with an entry in `unknown[]`, so a profile written before it reads back the same.
   */
  bmi2?: boolean | null;
  /** ARM: 8-bit dot product. */
  dotprod: boolean | null;
  /** x86: half-precision conversion. */
  f16c: boolean | null;
  /** x86: fused multiply-add. */
  fma: boolean | null;
  /** ARM: half-precision arithmetic. */
  fp16: boolean | null;
  /** ARM: 8-bit integer matrix multiply. */
  i8mm: boolean | null;
  /** ARM: the base vector set. */
  neon: boolean | null;
  /** ARM: the scalable matrix extension. */
  sme: boolean | null;
  /** ARM: scalable vectors. */
  sve: boolean | null;
  /** ARM: scalable vectors, second version. */
  sve2: boolean | null;
};

/** The processor's figures. */
export type CpuReading = {
  /** The share of all logical processors' time that was not idle, 0 to 100. Absent: not read. */
  busy_percent?: number | null;
};

/** Who made the processor. */
export type CpuVendor = "intel" | "amd" | "apple" | "qualcomm" | "arm" | "ampere" | "other";

/** Who last decided the sharing switch (D-F18-10). */
export type DecidedBy = "setup" | "cli" | "flag" | "controller";

/**
 * The block the knowledge-base client derives from `classes/rules.yaml`.
 *
 * It is here because knowledge-base predicates read `summary.*` (knowledge-base design §3.3).
 * `fire-probe` never fills it: every boundary, margin and gate in it is knowledge-base data
 * (spec F02, D-F02-12).
 */
export type DerivedSummary = {
  /**
   * The device the rules consider best for inference. Every family rule tests it, so it is
   * derived first, from the facts the probe reports for each device: vendor, kind, total and
   * free memory, shared memory, compute capability and which backends enumerated it.
   */
  best_device_id: DeviceId | null;
  /**
   * Backends the rules consider blocked, each with its reason and the recipe that fixes it,
   * so a predicate can reach all three.
   */
  blocked_backends: BlockedBackend[];
  /** Which knowledge-base release derived this block. */
  derived_with: DerivedWith | null;
  /**
   * How many graphics processors the probe found. Derived from `gpus[]`, because a predicate
   * cannot count an array.
   */
  gpu_count: number | null;
  /** The distinct vendors among them, so a rule can see that they are mixed. */
  gpu_vendors: GpuVendor[];
  /** `family.tier`, as the rules name it. */
  hardware_class: string | null;
  /** The situational tags. */
  tags: string[];
  /** Backends the rules consider usable. */
  usable_backends: string[];
  /**
   * Memory available for model weights, per placement, as the rules compute it. In gibibytes,
   * while every fact it is computed from is in bytes — which is why both carry their unit in
   * the field name.
   */
  usable_model_memory_gib: UsableModelMemory;
  /**
   * Warnings the rules added to the probe's own.
   *
   * Every verdict about a driver belongs here, not in [`MachineProfile::warnings`]: codes such
   * as `DRIVER_TOO_OLD`, `DRIVER_TOO_OLD_FOR_CUDA13` and `DRIVER_BELOW_OLLAMA_MIN` each need a
   * minimum version, and minimum versions are knowledge-base data (spec F02, D-F02-32). The
   * probe reports the facts they are decided from: `gpus[].driver.version`,
   * `gpus[].driver.max_cuda`, `gpus[].driver.date` and `gpus[].compute.cuda_cc`.
   */
  warnings: string[];
};

/** Which knowledge-base release derived a summary. */
export type DerivedWith = {
  /** The release number. */
  kb_release: number;
  /** The version of the rules file inside it. */
  rules_version: string;
};

/** The budget of one device: what the plan was allowed to use there, less its headroom. */
export type DeviceBudget = {
  /** The bytes the plan's slots may hold there together. */
  budget_bytes: number;
  /** The device: [`crate::RAM_DEVICE`], or a card's stable id in the machine profile. */
  device: string;
};

/**
 * The one device an instance is started on, as F04 resolved it when it registered the
 * instance (spec F04, D-F04-117): what a start maps to the program's selector (D-F10-63).
 */
export type DeviceChoice = {
  /** The backend of the build the instance runs. */
  backend: Backend;
  /** The plan's device, by its stable id in the machine profile. */
  device: string;
  /** The environment variable the selector is handed in. */
  env: string;
  /** What the selector takes. */
  identifier: DeviceIdentifier;
  /**
   * The device's identifier of that kind, as the profile states it: its UUID, or its Vulkan
   * UUID — or what `key_kind` says it is instead.
   */
  key: string;
  /**
   * What `key` is where it is not the identifier's own kind (spec F04, D-F04-145; F10,
   * D-F10-85). Absent: it is.
   */
  key_kind?: DeviceKeyKind | null;
};

/**
 * How full a device of a plan is (spec F06, D-F06-94): the share of its usable memory that is
 * held, and the word of the release's thresholds for that share.
 */
export type DeviceFill = {
  /**
   * The id of the first `fill_labels` entry the share is below (`room`, `snug`, `tight`
   * today). The words a person reads for it are the page's and the terminal's; an id they
   * have no word for is shown as the share alone. Absent: the release states no labels.
   */
  label?: string | null;
  /** Held bytes over usable bytes, from nought to one. */
  share: number;
};

/** One card's free memory at one moment. */
export type DeviceFree = {
  /** The card's stable id. */
  device: string;
  /**
   * What it had free, in bytes. Absent: the probe could not read it — the driver gave no
   * figure, or the reading timed out — and the start went on with the view unknown.
   */
  free_bytes?: number | null;
};

/**
 * A stable identifier for one device of the machine (spec F02, D-F02-8).
 *
 * Never an enumeration index: the same device has different indices in different interfaces.
 */
export type DeviceId = string;

/** What a program's device selector takes (spec F10, D-F10-63). */
export type DeviceIdentifier = "uuid" | "vulkan_index" | "none";

/** What a [`DeviceChoice`]'s key is, where it is not the identifier's own kind. */
export type DeviceKeyKind = "bus_address";

/** One device of the residency manager's ledger. */
export type DeviceLedger = {
  /** What the plan may hold there, from `active.json`. */
  budget_bytes: number;
  /** The device: [`crate::RAM_DEVICE`], or a card's stable id. */
  device: string;
  /** What the machine says is free there now, in bytes. Absent: the machine did not say. */
  free_now_bytes?: number | null;
  /**
   * The claims of every instance that is starting, ready, or stopping and not yet reported
   * gone, summed.
   */
  held_bytes: number;
};

/** The memory planned on one device. */
export type DeviceMemory = {
  /** What the knowledge base's class rules allow a model to use here. */
  budget_bytes: number;
  /**
   * The engine's buffers planned on this device. Absent when the engine's article states
   * none: the headroom is then the only allowance, and the plan's notes say so. Where the
   * article states them they are planned on the best device, and the figure is nought on any
   * other; [`MemoryPlan::buffers`] says what each part of it rests on.
   */
  buffers_bytes?: number | null;
  /** The device: a card's stable id, or [`RAM_DEVICE`]. */
  device: string;
  /**
   * How full the device is (spec F06, D-F06-94). Absent: the plan was made before a plan
   * stated it, or the device has no usable memory to be a share of.
   */
  fill?: DeviceFill | null;
  /**
   * What has to stay available here whenever the plan's engine is started (spec F06,
   * D-F06-113). Absent: the budget did not come from the memory the machine had available.
   */
  floor?: MemoryFloor | null;
  /** The margin the knowledge base's thresholds keep free here. */
  headroom_bytes: number;
  /** Context cache, at the plan's context. */
  kv_bytes: number;
  /** Weights, cache, state, buffers and working set together. */
  planned_bytes: number;
  /** The kind of memory it is. */
  pool: MemoryPool;
  /** What is left of the budget after the headroom and everything planned. */
  spare_bytes: number;
  /** Fixed per-sequence state of the layers that keep one. */
  state_bytes: number;
  /** Model weights. */
  weights_bytes: number;
  /**
   * The model's working set planned on this device (spec F06, D-F06-67): on the best device,
   * nought on any other. Absent: the slot holds none (`text`, `embeddings`, `rerank`), and
   * the plan is written as it was before there could be.
   */
  working_set_bytes?: number | null;
};

/** One graphics processor's figures. */
export type DeviceReading = {
  /** F02's id of the device. */
  id: DeviceId;
  /**
   * `true`: the id is not stable across starts (`DEVICE_ID_NOT_STABLE`, D-F02-8), so no
   * series is keyed on it. Absent: it is stable.
   */
  id_not_stable?: boolean;
  /** Its own memory, in bytes. Absent: not read. */
  memory_total_bytes?: number | null;
  /** Its own memory in use, in bytes. Absent: not read. */
  memory_used_bytes?: number | null;
  /** What it drew, in watts. Absent: not read. */
  power_watts?: number | null;
  /** Its temperature, in degrees Celsius. Absent: not read. */
  temperature_celsius?: number | null;
  /** How busy it was, 0 to 100. Absent: not read. */
  utilization_percent?: number | null;
};

export type DeviceRef = string;

/**
 * One device of a plan of several slots, as the review shows it (spec F09, D-F09-101): what the
 * plan may use there, what the resident slots hold, the largest on-demand slot beside them and
 * what is left.
 */
export type DeviceShare = {
  /**
   * What the plan's slots may hold there together: its usable memory less its headroom, as
   * the rankings planned against it.
   */
  budget_bytes: number;
  /** The device: `ram`, or a card's stable id. */
  device: string;
  /** The largest plan of an on-demand slot there: what must fit beside the residents. */
  largest_on_demand_bytes: number;
  /** What is left when the residents and the largest on-demand slot are loaded. */
  left_bytes: number;
  /** What the resident slots' plans hold there. */
  resident_bytes: number;
};

/**
 * What fetching one model file would cost, against the free space the probe reported.
 *
 * Nothing here downloads, reserves or writes anything: it is arithmetic over the pin's size and
 * the profile's volumes.
 */
export type DiskPlan = {
  /** The file. */
  artifact: KbRef;
  /** Bytes the file occupies once it is in the store. */
  disk_bytes: number;
  /** Bytes that would arrive over the network. */
  download_bytes: number;
  /**
   * Whether the file fits on the target volume. Absent when there is no target or the volume's
   * free space is not known.
   */
  fits?: boolean | null;
  /**
   * Whether the download is at or above the size the knowledge base asks consent for. Absent
   * when the knowledge base states no such size.
   */
  large_download?: boolean | null;
  /** What could not be worked out, and why. */
  problems: DiskProblem[];
  /** The volume the model store is on, by its device id. Absent when the probe marked none. */
  target?: string | null;
  /** The same question for every volume the probe reported, in its order. */
  volumes: VolumeFit[];
};

/** Something the disk plan could not work out. */
export type DiskProblem = {
  /** What is wrong, as a stable code. */
  code: DiskProblemCode;
  /** What is wrong, in a sentence. */
  detail: string;
};

/** What a disk plan may be unable to work out. */
export type DiskProblemCode = "SIZE_UNKNOWN" | "NO_STORE_VOLUME" | "FREE_SPACE_UNKNOWN" | "STORE_VOLUME_READ_ONLY" | "DOES_NOT_FIT" | "LARGE_DOWNLOAD_SIZE_NOT_STATED";

/** One download of the plan, with what the release's pin says about it. */
export type Download = {
  /** The artifact. */
  artifact: KbRef;
  /** Its size in bytes. */
  bytes: number;
  /**
   * The consent flags this download raises on this machine, as the executor's own consent
   * check computes them (spec F09, D-F09-48). Empty: none that could be judged — beside an
   * entry of `not_known`, that is not "none".
   */
  consent?: ConsentFlag[];
  /** What it costs against this machine's volumes, for a model file. */
  disk?: DiskPlan | null;
  /**
   * The file found on this machine that this pin is, adopted in place of the download (spec
   * F05, D-F05-46): the store it was found in, and whether it is linked or copied. Absent: it
   * is downloaded.
   */
  found?: FoundSource | null;
  /**
   * Whether the host hands it only to an account that accepted the publisher's terms. Absent
   * means not known, and never "no".
   */
  gated?: boolean | null;
  /** The hosts it would come from. */
  hosts: string[];
  /** The licence, as the pin words it. Absent when the release has no pin for it. */
  licence?: string | null;
  /**
   * What is not known about this download, each with its code. Empty: nothing is unknown,
   * or the review was written by a build that did not say.
   */
  not_known?: DownloadNote[];
  /**
   * Whether the user has to accept a licence first. Absent means **not known** — the release
   * has no pin for the artifact, or the pin does not say — and never "no" (D-F09-40).
   */
  requires_acceptance?: boolean | null;
  /**
   * Whether the licence restricts what the result may be used for. Absent: the pin does
   * not state it, which is never read as "no restriction".
   */
  restricted?: Restriction | null;
  /** What it is for. */
  what: DownloadFor;
};

/**
 * What one pin means for a download: the answer of the one function that reads a pin for
 * consent, `fire_recipe::download_facts`. The preview and the review's download rows are both
 * built from it.
 */
export type DownloadFacts = {
  /** The artifact, by its pin's id. */
  artifact: KbRef;
  /** The pin's size, in bytes. */
  bytes: number;
  /**
   * The consent flags this download raises. Empty: it raises none — which, beside a note,
   * means "none that could be judged".
   */
  flags: ConsentFlag[];
  /**
   * The file found on this machine that the plan adopts in place of the download (spec F05,
   * D-F05-45, D-F05-46). Absent: the pin is downloaded.
   */
  found?: FoundSource | null;
  /**
   * Whether the host gives the file only to a signed-in account that was granted access.
   * Absent: the pin does not state it; `notes` holds `GATED_NOT_STATED`.
   */
  gated?: boolean | null;
  /** What is not known about this download, each with its code. */
  notes: DownloadNote[];
  /**
   * Whether a licence has to be accepted first. Absent: the pin does not state it. It is
   * unknown, is never written as `false`, and `notes` holds `ACCEPTANCE_NOT_STATED`.
   */
  requires_acceptance?: boolean | null;
  /**
   * Whether the licence restricts what the result may be used for. Absent: the pin does not
   * state it; it is never read as `none`, and `notes` holds `RESTRICTION_NOT_STATED`.
   */
  restricted?: Restriction | null;
};

/** What a download is for. */
export type DownloadFor = "model" | "step";

/**
 * Something about a download that is **not known**, said with its code. A fact that is not
 * stated raises no consent flag and is never decided either way in silence.
 */
export type DownloadNote = "ACCEPTANCE_NOT_STATED" | "GATED_NOT_STATED" | "RESTRICTION_NOT_STATED" | "LARGE_DOWNLOAD_SIZE_NOT_STATED" | "METERED_NOT_KNOWN";

/** The file that drafts for a model, as a pin of the release. */
export type Drafter = {
  /** The file, by its pin's id. */
  artifact: KbRef;
  /** The file's SHA-256. */
  sha256: string;
};

/**
 * How an engine drafts tokens ahead and checks them, in place of making each in turn (spec F06,
 * D-F06-114). How much that gains depends on the text, so a speed measured with it is compared
 * with no speed measured without.
 */
export type Drafting = {
  /** The file that drafts. Absent: nothing is drafted, or the model drafts by itself. */
  drafter?: Drafter | null;
  /**
   * The method, in the knowledge base's word for it: `none` where nothing is drafted, and
   * `unstated` where it is not known.
   */
  method: string;
};

/** How a driver presents a device on Windows, or which module serves it on Linux. */
export type DriverModel = "wddm" | "tcc" | "mcdm" | "open" | "proprietary";

/** How a Windows driver package is built (spec F02, D-F02-78). */
export type DriverPackaging = "dch" | "standard";

/**
 * Who a Windows driver package names as its provider (spec F02, D-F02-78). A computer maker's
 * customised package often names the card's maker, so `card_maker` says whose name the package
 * carries, not that it is the card maker's generic package.
 */
export type DriverProvider = "card_maker" | "computer_maker" | "microsoft" | "other";

/** One part of the policy in force, with where it came from. */
export type Effective = {
  /** Where it came from. */
  source: PolicySource;
  /** The value in force. */
  value: RiskySteps;
};

/** One part of the policy in force, with where it came from. */
export type Effective2 = {
  /** Where it came from. */
  source: PolicySource;
  /** The value in force. */
  value: RebootPolicy;
};

/** One part of the policy in force, with where it came from. */
export type Effective3 = {
  /** Where it came from. */
  source: PolicySource;
  /** The value in force. */
  value: UpdateMode;
};

/** One part of the policy in force, with where it came from. */
export type Effective4 = {
  /** Where it came from. */
  source: PolicySource;
  /** The value in force. */
  value: LicencePolicy;
};

/** One part of the policy in force, with where it came from. */
export type Effective5 = {
  /** Where it came from. */
  source: PolicySource;
  /** The value in force. */
  value: boolean;
};

/**
 * The policy in force (D-F19-4): what the server, the command line, the dashboard and a
 * controller read.
 */
export type EffectivePolicy = {
  /** The licences a policy accepts. */
  licences: Effective4;
  /** Restarts. */
  reboot: Effective2;
  /** Steps of class S3 and S4. */
  risky_steps: Effective;
  /** Whether anonymous results are shared. */
  share_results: Effective5;
  /** Who applies a release of Fire. */
  updates: Effective3;
};

/**
 * How the person is asked for an administrator when the helper is started (spec F04,
 * D-F04-148; F12, D-F12-64 and D-F12-69). The launcher says it before it starts the program
 * that asks, so a view can tell the person where to look. Fire never sees a password either
 * way.
 */
export type ElevationPrompt = "system" | "terminal";

/** Who ended a process. */
export type EndedBy = "itself" | "fire";

/**
 * What `POST /fire/v1/shutdown` answers, with `202`, before the server begins to end
 * (`AR-F12-F16-1`): which server is ending.
 */
export type Ending = {
  /** The server that ends: `Status.server_id`. */
  server_id: ServerId;
};

/**
 * What went wrong, on the model endpoint: the local API's error body with two more members,
 * `type` and `param`, because clients of this shape read those two.
 *
 * The four members spec F11 takes from the local API's body — `code`, `exit_code`, `message`
 * and `reason` — are here under the same names and with the same meaning, so this document
 * parses as that one. That body's `holder_pid` belongs to one class the endpoint never
 * answers with, and is not here.
 */
export type EndpointErrorBody = {
  /** The class of the failure: one name, one number. */
  code: string;
  /** What a `fire` command that ran into this failure exits with. */
  exit_code: number;
  /** One fixed sentence for a person, built from nothing the client sent. */
  message: string;
  /**
   * The field of the request's body the answer is about. Written as `null` when the answer
   * is about no field: clients of this shape expect the member to be there.
   */
  param: string | null;
  /** The exact cause. Absent: the class has only one. */
  reason?: RefusalReason | null;
  /** The kind of failure, as clients of this shape name it. */
  type: ErrorType;
};

/** The body of every answer Fire itself writes on `/v1/*`. */
export type EndpointErrorDocument = {
  /** The failure. */
  error: EndpointErrorBody;
};

/** One ready-made command that sends one chat request to the endpoint (D-F12-67). */
export type EndpointExample = {
  /** The command, with the literal `<key>` where a key goes. */
  command: string;
  /** The model it names. */
  model: string;
  /** The shell it is written for. */
  shell: Shell;
};

/** The model endpoint, as `GET /fire/v1/status` states it. */
export type EndpointStatus = {
  /** Where the endpoint is: this server's own address and `/v1`. Never an engine's. */
  base_url: string;
  /**
   * For each model that is set up, one ready-made command per shell of this build's
   * operating system, with `<key>` where a key goes (D-F12-67). Written by a server with a
   * `Host`; absent otherwise.
   */
  examples?: EndpointExample[];
  /** Every model that is set up. Empty: none is. */
  models: ServedModel[];
};

/** One engine, as found. */
export type EngineInventory = {
  /** The endpoint the scan specification carries, where one is known. */
  endpoint: string | null;
  /** The knowledge base's slug for the engine. */
  id: KbRef;
  /** Whether an executable of the engine was found. */
  installed: boolean;
  /** A name for a person. */
  label?: string | null;
  /** Who supervises it. */
  managed_by: EngineManagedBy;
  /** Where the executable is, `~`-relative where it is under the home folder. */
  path: string | null;
  /** Whether it is running. `null` until F10 asks the endpoints (spec F02, Q-F02-9). */
  running: boolean | null;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /** Its version, where it could be read without running it. */
  version: string | null;
};

/** Who supervises an engine that is installed. */
export type EngineManagedBy = "none" | "fire" | "other";

/** Why the ingest refused a whole envelope (D-F18-22). */
export type EnvelopeRefusal = "ENVELOPE_INVALID" | "SCHEMA_UNKNOWN" | "KB_RELEASE_UNKNOWN" | "BODY_TOO_LARGE" | "RATE_LIMITED" | "UNAVAILABLE";

/** What went wrong. */
export type ErrorBody = {
  /** The class of the failure: one name, one number. */
  code: string;
  /** What a `fire` command that ran into this failure exits with. */
  exit_code: number;
  /**
   * The operation (`op_…`) or the run (`run_…`) that holds the machine, when the class is
   * `conflict` and the reason is `OPERATION_IN_PROGRESS` (D-F12-62).
   */
  holder?: string | null;
  /** The process that holds the single-writer lock, when the class is `state_locked`. */
  holder_pid?: number | null;
  /** One sentence for a person. */
  message: string;
  /** The stable code of the exact cause, in capitals, when the class has more than one. */
  reason?: string | null;
};

/**
 * The body of every refusal: the document `fire --json` prints for a failure (spec F15,
 * D-F15-3).
 */
export type ErrorDocument = {
  /** The failure. */
  error: ErrorBody;
};

/** The `type` clients of this shape read, by the class of the failure. */
export type ErrorType = "authentication_error" | "permission_error" | "invalid_request_error" | "not_found_error" | "service_unavailable_error";

/** An estimate with its evidence level. The metrics depend on the model type (spec F06). */
export type Estimate = {
  /** How much the numbers can be trusted. */
  level: EvidenceLevel;
  [name: string]: unknown;
};

/** The evidence a plan's figure rested on, in the knowledge base's words. */
export type EstimateLevel = "prior" | "class" | "exact" | "calibrated";

/** Where an estimate's numbers come from. */
export type EvidenceLevel = "prior" | "calibrated" | "measured";

/** When in an instance's life its process ended. */
export type ExitPhase = "starting" | "ready" | "stopping";

/** How a process ended. */
export type ExitReport = {
  /** When Fire saw that it had ended. */
  at: Timestamp;
  /** Who ended it. */
  by: EndedBy;
  /**
   * The exit code as the system reports it. Absent: it was ended by a signal or by Fire and
   * no code exists. Absent is never `0`.
   */
  code?: number | null;
  /**
   * The ids of the release's troubleshooting articles whose declared signal matched the
   * exit code or the end of the captured output. Empty: no article's signal matched — which
   * says nothing about why it ended.
   */
  fixes: KbRef[];
  /** Where the captured output is, relative to the state root, with forward slashes. */
  log: string;
  /** When in its life it ended. */
  phase: ExitPhase;
  /**
   * The signal that ended it, as the system numbers it. Absent: it was not ended by a
   * signal, or the system has none.
   */
  signal?: number | null;
};

/**
 * An install Fire did not make, as an instance of it is registered (spec F10, D-F10-130).
 * Everything here is what the scan found; nothing of it was checked by Fire.
 */
export type ExternalInstall = {
  /** The scan specification that found it, by the knowledge base's id. */
  found_by: KbRef;
  /** Where the install is, as the probe shows it. Absent: the probe did not say. */
  install?: string | null;
  /**
   * The accounts its server may run as, as the system writes each (`uid:<n>` on Linux and
   * macOS, an account's identifier on Windows): at `user` scope the person Fire runs as, who
   * owns the install's files; at `system` scope the install's service account and the
   * system's own accounts. A socket on its port owned by any other is not the install's
   * (`EXTERNAL_NOT_ITS_OWNER`). Empty: none is known, and nothing is asked of it.
   */
  owners: string[];
  /** The loopback port its server answered on when the scan asked it. */
  port: number;
  /** What controlling it would touch: the user's session or the system. */
  scope: ServiceScope;
};

/** A path into the machine profile, the plan or what is installed. */
export type FactPath = string;

/** Where one fact came from and how much it can be trusted. */
export type FactSource = {
  /** How much it can be trusted. */
  confidence: Confidence;
  /** Where the value came from. */
  source: Source;
};

/** A candidate that was kept out. */
export type FilteredCandidate = {
  /** The candidate. */
  candidate: Candidate;
  /**
   * For a slot other than `text`: its estimate in the slot's own figure, when the estimator
   * got that far.
   */
  estimate?: SlotEstimate | null;
  /** Its memory plan, when the planner got that far. */
  memory?: MemoryPlan | null;
  /** Every reason it was kept out. Never empty. */
  reasons: Reason[];
  /** Its speed estimate, when the estimator got that far. */
  speed?: SpeedEstimate | null;
};

/**
 * What state the machine's setup is in.
 *
 * The vocabulary is the design's. A server says [`FireState::New`] while no model is set
 * up, [`FireState::Ready`] when every model that is set up is served, and
 * [`FireState::Degraded`] when one is not (D-F12-48); the other members are here so that a
 * client written today already knows every word it can be told.
 */
export type FireState = "new" | "setting_up" | "ready" | "degraded" | "tuning" | "updating" | "error";

/** A switch: its value and whether this server changes it. */
export type FlagSetting = {
  /** On or off. */
  value: boolean;
  /** Whether `POST /fire/v1/settings` changes it here. */
  writable: boolean;
};

/** One file of a build that is a folder (D-F05-34). */
export type FolderFile = {
  /** The file's pin in `index/artifacts.json`, of kind `model-file`. */
  artifact: string;
  /**
   * Where the file lies in the folder, relative to it, as the release writes it. It is text
   * here, so that one path the catalog refuses keeps its build out and not the whole entry:
   * the catalog holds it to the form of [`crate::recipe::FolderPath`], and to the rules of
   * D-F05-34, before it names anything on the disk.
   */
  path: string;
  [name: string]: unknown;
};

/** A folder setting: its value and whether this server changes it. */
export type FolderSetting = {
  /** The folder. Absent: under the state root. */
  value?: string | null;
  /** Whether `POST /fire/v1/settings` changes it here. */
  writable: boolean;
};

/** What the machine is. */
export type FormFactor = "laptop" | "desktop" | "server" | "tablet" | "handheld" | "vm" | "unknown";

/**
 * What the release's scan specifications found on the machine (spec F02, D-F02-83). A member
 * that is `null` has an entry in `unknown[]` saying why.
 */
export type FoundFacts = {
  /**
   * The ids of those installs whose server answered the one request its liveness names
   * (spec F02, D-F02-73; F03, D-F03-51). Absent: nothing was asked.
   */
  answering?: KbRef[] | null;
  /**
   * The ids of the release's `engine-install` specifications whose install is here (spec
   * F03, D-F03-51). Absent: the release names none, or none was looked for.
   */
  installs?: KbRef[] | null;
  /**
   * The ids of the `shared-library` specifications whose library is there. `[]`: none of
   * them is.
   */
  libraries: KbRef[] | null;
  /** The ids of those looked for and not there, so that an absence is a fact. */
  libraries_missing: KbRef[] | null;
  /**
   * The ids of the release's `model-store` specifications whose store is here (spec F03,
   * D-F03-51). Absent: the release names none, or none was looked for.
   */
  stores?: KbRef[] | null;
};

/**
 * A file found on this machine, as a plan adopts it into the store in place of a download
 * (spec F05, D-F05-46). Its path is not here: no action holds a path outside the state root.
 * The executor finds the file again by what the store remembers, and reads it whole.
 */
export type FoundSource = {
  /**
   * Whether it may be linked into the store rather than copied (D-F05-45): `user` scope and
   * a store that names its files by their digest. A link refused by the volume is a copy.
   */
  link: boolean;
  /** The store the scan found it in, by the knowledge base's slug. */
  store: KbRef;
};

/** The backends, per device. */
export type GpuBackends = {
  /** NVIDIA's compute stack. */
  cuda: BackendStatus;
  /** Windows' machine-learning interface over the graphics interface. */
  directml: BackendStatus;
  /** Apple's graphics and compute interface. */
  metal: BackendStatus;
  /** AMD's compute stack. */
  rocm: BackendStatus;
  /** Intel's compute stack. */
  sycl: BackendStatus;
  /** The cross-vendor graphics and compute interface. */
  vulkan: BackendStatus;
};

/** What the device can compute, in the vendor's own terms. */
export type GpuCompute = {
  /** AMD's target name (`gfx1100`). */
  amd_gfx: string | null;
  /**
   * The generation token of an Apple graphics core (`g14x`), as the system's registry names
   * it. Which chip a token is, is knowledge-base data.
   */
  apple_generation: string | null;
  /**
   * The device's compute units, counted the way its vendor counts them: Apple's graphics
   * cores, AMD's compute units, Intel's Xe cores. Only comparable within one vendor.
   */
  core_count: number | null;
  /** NVIDIA's compute capability (`8.6`). */
  cuda_cc: string | null;
  /** Apple's device family (`apple9`): the highest family the device says it supports. */
  metal_family: string | null;
};

/** The driver behind a device. */
export type GpuDriver = {
  /** The driver's date, `YYYY-MM-DD`. */
  date: string | null;
  /**
   * The kernel module that drives the device on Linux (`amdgpu`, `i915`, `xe`, `nvidia`,
   * `nouveau`), which tells an open-source module from a vendor's.
   */
  kernel_module: string | null;
  /** The highest version of the vendor's compute stack this driver serves. */
  max_cuda: string | null;
  /** How the driver presents the device. */
  model: DriverModel | null;
  /**
   * How the driver package is built, on Windows (spec F02, D-F02-78; `KR-FPROBE-5`). Left out
   * of the document when not read, with an entry in `unknown[]`.
   */
  packaging?: DriverPackaging | null;
  /** Who the driver package names as its provider, on Windows (spec F02, D-F02-78). */
  provider?: DriverProvider | null;
  /**
   * The version as the operating system stores it, where the two differ
   * (`31.0.15.3713`).
   */
  raw_version: string | null;
  /** The version as the vendor writes it (`537.13`). */
  version: string | null;
  /**
   * The version of the cross-vendor graphics interface the device's driver offers
   * (`1.3.280`), as the interface's loader reports it (spec F02, D-F02-39).
   */
  vulkan_api: string | null;
};

/** One graphics processor that could run inference. */
export type GpuFacts = {
  /** Which backends enumerated it. */
  backends: GpuBackends;
  /** What it can compute. */
  compute: GpuCompute;
  /** Who may open a compute context on it (NVIDIA). */
  compute_mode: ComputeMode | null;
  /** The driver. */
  driver: GpuDriver;
  /** Whether it also drives a display, which reduces the memory free for inference. */
  drives_display: boolean | null;
  /** The stable device id (spec F02, D-F02-8). */
  id: DeviceId;
  /** Discrete, integrated or virtual. */
  kind: GpuKind;
  /**
   * Its direct links to other graphics processors. Empty is a fact when the vendor's library
   * was asked; otherwise an entry in `unknown[]` says why.
   */
  links: GpuLink[];
  /**
   * The adapter's locally unique id on Windows, as sixteen hexadecimal characters: what the
   * graphics interface and the Vulkan loader enumerate it by. It changes when the machine
   * starts again, so it maps a device to an engine's index and is never an id
   * (spec F02, D-F02-53).
   */
  luid: string | null;
  /**
   * Its memory heaps, each with the budget the driver gives this process. Empty with an
   * entry in `unknown[]` when the interface that lists them could not be asked.
   */
  memory_heaps: GpuMemoryHeap[];
  /**
   * Whether it is split into partitions now (NVIDIA's multi-instance mode); a card in that
   * mode cannot be used whole.
   */
  mig_enabled: boolean | null;
  /** Whether that mode changes at the next reset. */
  mig_pending: boolean | null;
  /** The marketing name. Display only. */
  name: string | null;
  /**
   * Whether this entry is a partition of a larger device rather than the whole of one — a
   * slice of a datacentre device, or a share handed to a guest. A partition's memory is its
   * own, not the card's.
   */
  partitioned: boolean | null;
  /** Its identifiers on the bus. */
  pci: GpuPci;
  /** The link to the processor. */
  pcie: PcieLink;
  /** The power limit the driver reports, which laptops often do not. */
  power_limit_watts: number | null;
  /**
   * The processes using it right now. `null` is "could not be seen" and has an entry in
   * `unknown[]`; an empty list is "none" — the two never stand for each other
   * (spec F02, D-F02-50).
   */
  processes: GpuProcess[] | null;
  /**
   * On a shared-memory device, how much memory the system recommends one process keep on it
   * at once (Apple's working-set size).
   */
  recommended_working_set_bytes: number | null;
  /** Whether it can be unplugged. */
  removable: boolean | null;
  /** Main memory the device may address, on a shared-memory device. */
  shared_memory_bytes: number | null;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /** The vendor's device identifier, where it has one. */
  uuid: string | null;
  /** Who made it. */
  vendor: GpuVendor;
  /** Device memory free right now, which the desktop and other software move constantly. */
  vram_free_bytes: number | null;
  /** The device's own memory. */
  vram_total_bytes: number | null;
  /**
   * The device's id in the Vulkan loader's list (`deviceUUID`), which a Vulkan engine's own
   * device list can be matched by (spec F02, D-F02-53).
   */
  vulkan_uuid: string | null;
};

/** What kind of graphics processor it is. */
export type GpuKind = "discrete" | "integrated" | "virtual" | "unknown";

/** A direct link from one graphics processor to another (spec F02, D-F02-44). */
export type GpuLink = {
  /** How many links of that kind are active between the two. */
  count: number;
  /** What kind of link. */
  kind: GpuLinkKind;
  /** The device at the far end. */
  peer: DeviceId;
};

/** What kind of direct link joins two graphics processors. */
export type GpuLinkKind = "nvlink" | "xgmi";

/**
 * One memory heap of a device, as the cross-vendor graphics interface lists it
 * (spec F02, D-F02-39).
 */
export type GpuMemoryHeap = {
  /** How much of it the driver says this process could use now. */
  budget_bytes: number | null;
  /**
   * Whether it is the device's own memory, which is the memory that is fast for it. On a
   * shared-memory device that memory is main memory all the same.
   */
  device_local: boolean;
  /** Its size. */
  size_bytes: number;
  /** How much of it this process uses now. */
  usage_bytes: number | null;
};

/** The identifiers of a device on the bus. */
export type GpuPci = {
  /** The address, `0000:01:00.0`, where it is known. */
  address: string | null;
  /** The device identifier, as four hexadecimal characters. */
  device_id: string | null;
  /** The vendor identifier, as four hexadecimal characters. */
  vendor_id: string | null;
};

/** One process using a graphics processor right now (spec F02, D-F02-50). */
export type GpuProcess = {
  /**
   * The name of its program file, without a folder — never a path or an argument. Display
   * only; `null` where the system would not say.
   */
  name: string | null;
  /** Its process id. */
  pid: number;
  /** Device memory it holds, where the driver reports it. */
  used_memory_bytes: number | null;
};

/** Who made a graphics processor. */
export type GpuVendor = "nvidia" | "amd" | "intel" | "apple" | "qualcomm" | "other";

/** What a higher grant would change of one step's selection (spec F09, D-F09-79). */
export type GrantOffer = {
  /** The class the grant would have to reach. */
  class: SafetyClass;
  /** The variant it would select. */
  variant: string;
};

/**
 * The document of `GET /fire/v1/machine/class` and of `fire kb class --json`.
 *
 * The release and the rule set's own version are part of the answer, not decoration: a reader
 * comparing two answers needs to know which rules produced each.
 */
export type HardwareClass = {
  /** The device the rules choose to run on. */
  best_device_id?: string | null;
  /** The rule that chose it. */
  best_device_rule?: string | null;
  /** The hardware family. */
  family?: string | null;
  /** The class, when a rule claims the machine. */
  hardware_class?: string | null;
  /** Which reading of the machine this was derived from. */
  profile: ProfileSource;
  /** The release of the knowledge base whose rules derived this. */
  release: number;
  /** The version the rule set gives itself. */
  rules_version: number;
  /** The tags the rules attach to the machine. */
  tags: string[];
  /** The tier within the family. */
  tier?: Tier | null;
  /** The memory a model may use on this machine, in bytes. */
  usable_model_memory_bytes?: number | null;
  /** The rule that gave it. */
  usable_model_memory_rule?: string | null;
  /** What the derivation could not settle. A class with a warning behind it is one to distrust. */
  warnings: SummaryWarning[];
};

/** The answer to a profile's requirement. */
export type Held = "held" | "not_met" | "unknown" | "not_required";

/**
 * The data of the `hello` event: the stream is open and authenticated, and this is how it
 * behaves.
 */
export type Hello = {
  /** The version of the control plane: `v1`. */
  api_version: string;
  /** After how many seconds of silence a comment line is sent. */
  heartbeat_s: number;
  /** After how many seconds the server ends the stream; the reader then connects again. */
  lifetime_s: number;
};

/** The helper, against this release's (D-F17-44). */
export type HelperSummary = {
  /** Whether it is this release's: same digest, or at least the same protocol. */
  current: boolean;
  /** Whether a helper is placed where Fire looks for it. */
  placed: boolean;
  /** The protocol it speaks, when it is placed and answered. */
  protocol?: number | null;
};

/** A hypervisor the firmware or the processor names. */
export type HypervisorVendor = "microsoft" | "kvm" | "vmware" | "xen" | "qemu" | "parallels" | "virtualbox" | "apple" | "other";

/** One adapter that was left out, so the agent can explain why four "graphics cards" became one. */
export type IgnoredAdapter = {
  /** What the operating system calls it. Display only. */
  name: string;
  /** Why it was left out. */
  reason: IgnoredReason;
};

/** Why an adapter is not in `gpus`. */
export type IgnoredReason = "software_renderer" | "remote_display" | "usb_display_adapter" | "virtual_display" | "unknown_vendor";

/** How an install was made (D-F17-29). */
export type InstallMethod = "script" | "desktop" | "package" | "unmanaged";

/** Where Fire is installed and whom it runs as. */
export type InstallScope = "user" | "system";

/** How the install was made, and whether it may update itself. */
export type InstallSummary = {
  /** The install's folder, when there is a manifest. */
  dir?: string | null;
  /** How it was made. */
  method: InstallMethod;
  /** For one person, or for the machine. */
  scope: InstallScope;
  /** Whether this process may write the install's folder: `false` is notices only. */
  writable: boolean;
};

/** One instance in the residency manager's view. */
export type InstanceResidency = {
  /**
   * What it holds, per device, while it is starting, ready or stopping. Absent: its
   * definition claims nothing, and the ledger counts it as holding the whole budget of
   * every device (spec F11, D-F11-52).
   */
  claim?: MemoryClaim | null;
  /** Since when it has been ready with nothing in flight. Absent: it is busy, or not ready. */
  idle_since?: Timestamp | null;
  /**
   * What keeps it busy now: requests served or waiting for it, realtime sessions and jobs
   * running on it. `0` is a count.
   */
  in_flight: number;
  /**
   * When its last use ended: an answer, a session or a job's fetch. Absent: it was never
   * asked.
   */
  last_used?: Timestamp | null;
  /**
   * Why the last request for its load was refused (`NO_ROOM`, `MEMORY_NOT_AVAILABLE`,
   * `LOAD_FAILED`, `LOADING`). Absent: none was, since its last load.
   */
  load_refused?: RefusalReason | null;
  /** The model it serves. */
  model: KbRef;
  /** What is less than whole about it. Empty: nothing is. */
  notes?: ResidencyNote[];
  /**
   * The acts the server would accept for it now (D-F01-52): `load`, `unload`, in that order.
   * Empty: none.
   */
  offers?: Act[];
  /** Whether it stays loaded. */
  residency: ResidencyMode;
  /** The instance. */
  service_id: ServiceId;
  /** Its slot. */
  slot: string;
  /**
   * With `LOAD_FAILED`: the start's own code (spec F10, D-F10-17), which the data plane never
   * shows. Absent otherwise.
   */
  start_error?: StartError | null;
  /** Its state, as the supervisor says it. */
  state: ServiceState;
  /** Its last unload. Absent: it has not been unloaded since the server started. */
  unloaded?: Unloaded | null;
};

/** What the user wants from the machine, from speed at one end to capability at the other. */
export type Intent = "fastest" | "faster" | "balanced" | "smarter" | "smartest";

/**
 * Fire's own document of a job: what `POST /v1/videos` answers at once and `GET
 * /v1/videos/{job_id}` answers after, with `Fire-Source: router` (spec F11, D-F11-47). Built
 * from a [`JobRecord`]; no engine's id of the job is in it.
 */
export type JobDocument = {
  /** When it ended, in the same unit. Absent: it has not. */
  completed_at?: number | null;
  /** When it was made, in seconds since 1970-01-01 UTC, as clients of this shape expect. */
  created_at: number;
  /** Why it failed. Absent: it did not. */
  error?: JobFailure | null;
  /** The job's id. */
  id: JobId;
  /** The model it was made for. */
  model: KbRef;
  /** Always `video`. */
  object: JobObject;
  /** Where it stands, in Fire's words. */
  status: JobState;
};

/** Why a job ended without its output. The list is closed. */
export type JobError = "ENGINE_FAILED" | "ENGINE_RESTARTED" | "JOB_TIMEOUT" | "OUTPUT_TOO_LARGE" | "UPSTREAM_INVALID" | "RESULT_NAME_REFUSED" | "CANCELLED";

/** Why a job failed, as its document shows it. */
export type JobFailure = {
  /** The code. */
  code: JobError;
  /** The code's sentence. */
  message: string;
};

export type JobId = string;

/** The word clients of this shape expect in a job document's `object`. */
export type JobObject = "video";

/** Where a job stands. */
export type JobState = "queued" | "running" | "done" | "failed" | "cancelled";

/**
 * What follows the literal of a prefixed value (spec F04, D-F04-172): one of the values that
 * are not text. Never text, which is joined when the recipe is resolved, and never another
 * prefixed value.
 */
export type JoinedValue = {
  /** Which of the service's own references is filled in when the process starts. */
  late: ServiceRef;
} | {
  /** The path relative to the state root, with forward slashes. */
  path: string;
} | {
  /** The artifact, by its pin's id. */
  stored: KbRef;
} | {
  /** The build, by the id of its main pin. */
  stored_folder: KbRef;
};

/** What a journal record is about. */
export type JournalKind = "transition" | "brain" | "step" | "result" | "undo" | "note";

/** One line of a run's journal. Append-only; `seq` rises by one per record. */
export type JournalRecord = {
  /** When the record was written. */
  at: Timestamp;
  /**
   * For a brain call: the brain, a hash of the prompt, the output, the validation result.
   * Owned by spec F07.
   */
  brain?: {
    [name: string]: unknown;
  } | null;
  /** How long it took, in milliseconds. */
  duration_ms?: number | null;
  /** What the record is about. */
  kind: JournalKind;
  /** A short note for a person reading the journal. */
  message?: string | null;
  /** Named outputs of the step. Paths inside the state root are relative to it. */
  outputs?: {
    [name: string]: unknown;
  };
  /** How it ended. */
  result?: StepResult | null;
  /** The run. */
  run_id: RunId;
  /** The safety class of the step. */
  safety?: SafetyClass | null;
  /** Position in the journal, from 1. Assigned when the record is appended. */
  seq: number;
  /** The run's state when the record was written. */
  state: RunState;
  /** For a step, a result or an undo: which step. */
  step?: StepRef | null;
  /** For a transition: from which state to which. */
  transition?: Transition | null;
  /** The undo record of this effect, or the undo record this line reports as undone. */
  undo_ref?: number | null;
};

/** A calendar date, as the knowledge base writes it. */
export type KbDate = string;

/**
 * A weight-file format the knowledge base can pin.
 *
 * Not the probe's [`crate::ModelFormat`]: that one lists what a file found on disk can turn out
 * to be, including the formats Fire refuses to open, and this one lists what a model entry may
 * offer.
 */
export type KbModelFormat = "gguf" | "ggml" | "safetensors" | "mlx" | "onnx" | "openvino-ir" | "ctranslate2";

/** What Fire is working with right now. */
export type KbPosture = "fresh" | "stale" | "expired" | "none";

/**
 * A slug owned by the knowledge base: an engine, a model, a recipe, an artifact.
 *
 * Opaque here. The knowledge-base client (spec F03) is what gives it meaning.
 */
export type KbRef = string;

/** Where the knowledge base stands. */
export type KbStatus = {
  /** When Fire accepted it. */
  accepted: string | null;
  /** Whether a new system-level step may be started (spec F03, D-F03-20). */
  allows_system_steps: boolean;
  /**
   * The release's tier of model candidates and where it stands here (spec F03, §12.4).
   * Absent: the release has none, and nothing was taken from one.
   */
  candidates?: TierStatus | null;
  /** The channel in use. */
  channel: Channel | null;
  /** How many entries each index holds. */
  counts: {
    [name: string]: number;
  };
  /** When it was compiled. */
  created: string | null;
  /** When it expires. */
  expires: string | null;
  /** The keys announced for the next release. Shown, never trusted. */
  keys_next: string[];
  /** The knowledge base's schema major. */
  major: number | null;
  /** The manifest's SHA-256. */
  manifest_sha256: string | null;
  /** `fresh`, `stale`, `expired` or `none`. */
  posture: KbPosture;
  /** The release in use. */
  release: number | null;
  /** Which roles signed it. */
  roles: string[];
  /** The commit it was compiled from. */
  source_commit: string | null;
  /** The repository it was compiled from. */
  source_repo: string | null;
  /**
   * Whether the release in use is a test build of the knowledge base: its test models
   * laid over the catalogue, for the nightly (spec F03, D-F03-61). Absent: it is not.
   */
  test_build?: boolean;
  /** How its signatures were trusted. */
  trust: string | null;
  /** The keys this build trusts for the channel, as `<role>:<key id>`. */
  trusted_keys: string[];
};

/** A candidate the ranking kept out, with every reason. */
export type KeptOut = {
  /** The candidate. */
  candidate: Candidate;
  /**
   * For a slot other than `text`: its estimate in the slot's own figure, when the estimator
   * got that far.
   */
  estimate?: SlotEstimate | null;
  /** The candidate's identifier. */
  id: string;
  /** Its memory plan, when the planner got that far. */
  memory?: MemoryPlan | null;
  /** Every reason it was kept out. Never empty. */
  reasons: Reason[];
  /** Its speed estimate, when the estimator got that far. */
  speed?: SpeedEstimate | null;
  /**
   * For a build of a model nobody has run: where it is from, and its licence as the tier
   * states it (spec F09, D-F09-142). Absent for every curated candidate.
   */
  untested?: Untested | null;
};

/**
 * One reason the ranking kept candidates out, with how many it kept out and one of its
 * sentences.
 */
export type KeptOutFor = {
  /** How many candidates carry it. */
  candidates: number;
  /** The estimator's code. */
  code: ReasonCode;
  /** The estimator's sentence for the first of them, with the figures that decided it. */
  example: string;
};

export type KeyId = string;

/**
 * The document `fire keys list --json` prints and `GET /fire/v1/keys` answers: every key ever
 * made, in the order they were made.
 */
export type KeyList = {
  /** The keys. */
  keys: KeyShown[];
};

export type KeyName = string;

/** The body of `POST /fire/v1/keys`. */
export type KeyRequest = {
  /** The key's name. */
  name: KeyName;
};

/**
 * One key as `fire keys list` and `GET /fire/v1/keys` show it: never its text, and not its
 * digest either, which is of use to nobody who reads a list (spec F15, D-F15-22; spec F12,
 * D-F12-63).
 */
export type KeyShown = {
  /** When it was made. */
  created: Timestamp;
  /** The key's id. */
  key_id: KeyId;
  /** The name the user gave it. */
  name: string;
  /**
   * The acts the server would accept for it now (D-F01-52): `revoke` for a live key. Empty:
   * none, or the list was not made by a server that offers acts.
   */
  offers?: Act[];
  /** When it was revoked. Absent: the key is live. */
  revoked?: Timestamp | null;
};

/** The last exchange with the ingest, in short. */
export type LastExchange = {
  /** Rows accepted. */
  accepted: number;
  /** When it ended. */
  at: Timestamp;
  /** The receipt. */
  receipt_id: string;
  /** Rows refused, the whole envelope's included. */
  rejected: number;
  /** The HTTP status. */
  status: number;
};

/** The program an action starts, as a person is shown it. */
export type LaunchPreview = {
  /** The argument array. A value only a start has — the port — is shown as what it is. */
  args: ResolvedValue[];
  /** The program, relative to the state root, with forward slashes. */
  bin: string;
  /**
   * How the program will be confined on the plan's system (spec F10, D-F10-71): what that
   * system applies, before anything is started. A real start may find less, and says so.
   * Absent: the plan's system is not known.
   */
  confinement?: Confinement | null;
  /**
   * The one card it is started on, and how that card is named to it (spec F04, D-F04-117).
   * Absent: nothing is selected.
   */
  device?: DeviceChoice | null;
  /**
   * The names of the environment values it is started with. Names only: a value may be a
   * secret.
   */
  env: string[];
};

/**
 * What a launch token is handed over as: the body of `POST /fire/v1/launch-tokens`.
 *
 * This and [`Session`] are the only two documents of the server that hold a token, because
 * handing one over is what they are for.
 */
export type LaunchToken = {
  /** How long it can be used, in seconds. */
  expires_in_s: number;
  /** The token. It opens one session, once. */
  launch_token: string;
  /**
   * The server the token opens a session on (`AR-F12-F16-2`): `Status.server_id` of the
   * server that minted it. Absent in an answer of a server older than M7.
   */
  server_id?: ServerId | null;
};

/**
 * Which C library a Linux system runs on (spec F02, D-F02-43).
 *
 * An engine's prebuilt Linux archive is linked against one of them, at a minimum version, so a
 * recipe asks for both.
 */
export type LibcFamily = "glibc" | "musl" | "other";

/** Whether a licence asks for a process boundary. */
export type LicenceBoundary = "none" | "separate-process";

/** What told that a candidate's terms are its model's own and not its tag's. */
export type LicenceBy = "base" | "architecture";

/** The licence class of a family, as the licences policy names its classes. */
export type LicenceClass = "permissive" | "revenue-capped" | "non-commercial" | "territorial" | "mixed" | "copyleft" | "use-policy" | "business-restricted" | "research-only";

export type LicenceClassWord = string;

/** Licences in the policy (D-F19-13). */
export type LicencePolicy = {
  /**
   * Plain licences are accepted on the operator's behalf: the consent `licence` is the
   * policy's to give.
   */
  accept: boolean;
  /**
   * The restrictions a model's licence may carry and still be planned, and for which the
   * consent `restricted_licence` is the policy's to give. Never `none`.
   */
  restrictions: Restriction[];
};

/** The strongest step a licence class needs before Fire downloads what it covers. */
export type LicenceUi = "none" | "notice" | "accept" | "off-by-default";

/** The extra address the data plane is served on while attached (D-F19-22). */
export type ListenExtra = {
  /**
   * An IP address literal of a private network, or a loopback address other than
   * `127.0.0.1`.
   */
  address: string;
  /** Lower-case DNS names the listener also answers to in `Host`, at most eight. */
  hostnames?: string[];
  /** The port, 1024 to 65535. Absent: the main listener's. */
  port?: number | null;
};

/** The extra address as the view shows it: the attachment's, with where the listener stands. */
export type ListenExtraView = {
  /** The address. */
  address: string;
  /** The host names it answers to. */
  hostnames?: string[];
  /** The port in use: the attachment's, or the main listener's. */
  port?: number | null;
  /** Why it failed, when it did. */
  reason?: ListenReason | null;
  /** Where it stands. */
  state: ListenState;
  /**
   * The base64 SHA-256 of the certificate's public-key information: what a client pins
   * (D-F19-23). Absent until the listener has a certificate.
   */
  tls_spki_sha256?: string | null;
};

/** Why the extra listener could not open (D-F19-22, D-F19-31). */
export type ListenReason = "ADDRESS_NOT_HELD" | "ADDRESS_IN_USE" | "TLS_FAILED";

/** Where the extra listener stands (D-F19-8). */
export type ListenState = "listening" | "failed" | "closed";

/**
 * The tier listed, as `fire models --untested` prints it and `GET /fire/v1/catalog/untested`
 * answers (spec F15, D-F15-61; F12, D-F12-145). Nothing is ranked: every line is a model
 * nobody here has run, not yet tested, and is shown with its licence as the tier states it.
 */
export type Listing = {
  /**
   * The first of them, the most downloaded first on the tier's own scale of 0 to 9, then by
   * repository: at most the number asked for.
   */
  lines: CandidateLine[];
  /**
   * How many lines of the tier hold every word searched for: every line that reads, when
   * nothing was searched for.
   */
  matched: number;
  /** How many lines of the tier did not read and were passed over. */
  unreadable: number;
};

/** One start of an instance, measured. */
export type LoadReport = {
  /**
   * The machine's available memory straight after the proof, in bytes. Absent: the system
   * did not give it.
   */
  available_after_bytes?: number | null;
  /**
   * The machine's available memory just before the process was created, in bytes. Absent:
   * the system did not give it.
   */
  available_before_bytes?: number | null;
  /**
   * The window just before the process was created, when the engine used nothing: its
   * `cpu_busy_percent` is all other programs.
   */
  before: LoadSample;
  /**
   * The instances that were running while this one loaded (spec F10, D-F10-77): their idle
   * work is in `before.cpu_busy_percent` as other programs'. Empty: it loaded alone.
   */
  beside?: ServiceId[];
  /**
   * The free memory of each card the claim names, read just before the process was created
   * (spec F10, D-F10-76), in the claim's order. Empty: the claim names no card.
   */
  cards_before?: DeviceFree[];
  /** The window that brackets the load, naming the instance. */
  during: LoadSample;
  /**
   * From the creation of the process to the moment the last `ready` probe held, in
   * milliseconds on the monotonic clock. The proof is not in it.
   */
  load_ms: number;
  /** The process, sampled straight after the proof, or after `ready` when there is none. */
  process: ProcessSample;
  /**
   * How long the proof took, in milliseconds. Absent: the definition has no proof, so none
   * was made. Absent is never "it took no time".
   */
  proof_ms?: number | null;
  /** When the last `ready` probe held. */
  ready_at: Timestamp;
  /** The instance that was started. */
  service_id: ServiceId;
  /** When the process was created. */
  spawned: Timestamp;
};

/**
 * What the machine was doing over a stated window.
 *
 * There is no field that says "busy": whether twenty per cent is busy is a threshold, and
 * thresholds are knowledge-base data. These are the `load.*` facts a benchmark profile's
 * `require` reads.
 */
export type LoadSample = {
  /** When the window ended. */
  at: Timestamp;
  /**
   * The share of all logical processors' time that was not idle, by every program on the
   * machine, the engine included: per cent, 0 to 100. Absent: the counter could not be
   * read, or the window was too short to mean anything.
   */
  cpu_busy_percent?: number | null;
  /**
   * The same, less the share the named instance's own processes used in that window: per
   * cent, 0 to 100, never below nought. Absent: no instance was named, its processor time
   * could not be read, or `cpu_busy_percent` is absent.
   */
  cpu_other_percent?: number | null;
  /** How many logical processors the percentages are of. */
  logical_processors: number;
  /**
   * What the system says a new program could take without pushing others out, in bytes: the
   * probe's own reading. Absent: the system did not give it.
   */
  memory_available_bytes?: number | null;
  /**
   * System memory installed, in bytes: the probe's own reading. Absent: the system did not
   * give it.
   */
  memory_total_bytes?: number | null;
  /** The length of time the sample covers, in milliseconds. */
  window_ms: number;
};

export type MachineId = string;

/** One machine, as read. */
export type MachineProfile = {
  /** Accelerators that are not graphics processors. */
  accelerators: Accelerator[];
  /** When the swinging values (free memory, free disk, battery) were read. */
  captured_at: Timestamp;
  /** The processor. */
  cpu: CpuFacts;
  /** How deep the probe went. */
  depth: ProbeDepth;
  /** Engines found on the machine. */
  engines: EngineInventory[];
  /**
   * What the release's scan specifications found (spec F02, D-F02-83; the knowledge base's
   * `KR-FPROBE-8`). Left out of the document when nothing was looked for.
   */
  found?: FoundFacts | null;
  /** The graphics processors that could run inference, in device-id order. */
  gpus: GpuFacts[];
  /** Adapters that were left out of `gpus`, and why. */
  ignored_adapters: IgnoredAdapter[];
  /** The machine, when a state root exists to take the id from. */
  machine_id?: MachineId | null;
  /** The quick measurements. Absent for a fast probe. */
  measurements?: Measurements | null;
  /** Main memory. */
  memory: MemoryFacts;
  /** Model stores found on the machine. */
  model_stores: ModelStore[];
  /** The network, without making a request. */
  network: NetworkFacts;
  /** Operating system, architecture and virtualisation. */
  os: OsFacts;
  /** Power and form factor. */
  power: PowerFacts;
  /** The version of Fire that produced it. */
  probe_version: string;
  /** Hash over the hardware-identity fields only (spec F02, D-F02-11). */
  profile_hash: string;
  /** Where the scan specification behind `engines` and `model_stores` came from. */
  scan_spec_source: ScanSpecSource;
  /** Always [`PROFILE_SCHEMA`]. It is in the document so a loose JSON file can be identified. */
  schema: string;
  /** Schema major of this document. */
  schema_version: number;
  /** The volumes Fire cares about. */
  storage: StorageVolume[];
  /**
   * **Derived elsewhere.** The knowledge-base client fills this from `classes/rules.yaml`;
   * `fire-probe` always leaves it `None` (spec F02, D-F02-12).
   */
  summary?: DerivedSummary | null;
  /** Every fact that is `null`, and why. */
  unknown: UnknownFact[];
  /** What the probe observed that an article may key on. */
  warnings: Warning[];
};

/** The highest class a run may be granted at: `--max-class`. */
export type MaxClass = "S2" | "S3" | "S4";

/** A benchmark record, and where it is. */
export type Measured = {
  /** The record's line in `bench/results.jsonl`, from 1. */
  line: number;
  /** The record. */
  record: BenchRecord;
};

/** One measurement. */
export type Measurement = {
  /** The device it was measured on, where it was one device. */
  device_id?: DeviceId | null;
  /** How long the measurement itself took. */
  duration_ms: number;
  /** What was measured. */
  kind: MeasurementKind;
  /**
   * What the machine was doing while this was measured: over the measurement's own
   * window, the share of the processors that was busy, the share that was busy with
   * programs other than the one measuring (per cent of all logical processors), and the
   * memory that was free (bytes) — spec F02; the figures are F10's `LoadSample`.
   * There is no field that says "busy": whether a reading taken under this load may be
   * planned from is the knowledge base's threshold. Absent: the load was not sampled —
   * which is not a statement that the machine was idle.
   */
  load?: LoadSample | null;
  /** Anything a reader of the number must know, such as a cache that could not be bypassed. */
  note?: string | null;
  /** Whether the machine was on mains power at the time. */
  on_ac: boolean | null;
  /** Its unit. */
  unit: MeasurementUnit;
  /** The number. */
  value: number;
};

/** What a measurement measured. */
export type MeasurementKind = "memory_bandwidth" | "disk_sequential_read" | "disk_random_read" | "gpu_memory_budget" | "gpu_allocation" | "download_speed";

/** The unit of a measurement's value, so nothing has to parse a unit out of a string. */
export type MeasurementUnit = "gbps" | "mbps" | "iops" | "bytes";

/** The quick measurements of one full probe, with the conditions they were taken in. */
export type Measurements = {
  /** How full the battery was. */
  battery_percent: number | null;
  /** The measurements, in the order they were taken. */
  entries: Measurement[];
  /** Whether the machine was on mains power. */
  on_ac: boolean | null;
  /** When they were taken. */
  taken_at: Timestamp;
};

/**
 * What the plan says an instance will hold, per device. Which bytes of a memory plan are the
 * claim is F06's to say.
 */
export type MemoryClaim = ClaimedMemory[];

/** Main memory. The bandwidth fields are what a decode-speed estimate is built on. */
export type MemoryFacts = {
  /** Memory that is free right now, which swings with whatever the user has open. */
  available_bytes: number | null;
  /**
   * The total data width of the modules, which is what bandwidth is computed from — the sum of
   * the modules' widths, not "channels × 64", because low-power memory reports many narrow
   * modules (spec F02, D-F02-17).
   */
  bus_width_bits: number | null;
  /**
   * The control-group limit, which is the real memory bound inside a container and is lower
   * than `total_bytes` when there is one (architecture §5).
   */
  cgroup_limit_bytes: number | null;
  /**
   * The most memory the system will commit — main memory plus the page file or swap — which
   * bounds how far mapped model weights can spill (spec F02, D-F02-52).
   */
  commit_limit_bytes: number | null;
  /** The memory committed right now, against that limit. */
  commit_used_bytes: number | null;
  /** The transfer rate the modules actually run at. */
  configured_mts: number | null;
  /**
   * `installed_bytes` less `total_bytes`: memory the system does not count, such as what the
   * firmware gave an integrated graphics processor before the system started. How much,
   * never why (spec F02, D-F02-77).
   */
  firmware_reserved_bytes?: number | null;
  /** On a unified-memory machine, the memory the graphics processor may hold at once. */
  gpu_wired_limit_bytes: number | null;
  /**
   * The memory the firmware's table lists as fitted, summed over its modules (spec F02,
   * D-F02-77; `KR-FPROBE-1`). Left out of the document when not read, with an entry in
   * `unknown[]`.
   */
  installed_bytes?: number | null;
  /** What the modules are. */
  kind: MemoryKind | null;
  /** From the probe's own measurement; absent in a fast probe. */
  measured_bandwidth_gbps: number | null;
  /** How many modules. */
  modules: number | null;
  /** How hard the system says it is pressed for memory right now (macOS's own level). */
  pressure: MemoryPressure | null;
  /** The transfer rate they are rated for, which can be higher. */
  rated_mts: number | null;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /**
   * How much of the recent time tasks stalled waiting for memory (Linux's pressure-stall
   * figures, spec F02, D-F02-61). Left out of the document when it holds nothing, so a
   * profile written before it reads back byte for byte; listed in `unknown[]` when not read.
   */
  stall?: MemoryStall | null;
  /** The page file or swap area. */
  swap_total_bytes: number | null;
  /** Derived from `bus_width_bits` and `configured_mts`. */
  theoretical_bandwidth_gbps: number | null;
  /** Installed memory, as the system reports it. */
  total_bytes: number;
  /** Whether the graphics processor shares this memory. */
  unified: boolean | null;
};

/**
 * What has to stay available beside a claim on memory the whole machine lives in (spec F10,
 * D-F10-141): the larger of a fixed amount and a share of what is available, and what the
 * thresholds keep on top. The knowledge base's margin, carried as it was stated, so that a start
 * works it out from the memory that is available then.
 */
export type MemoryFloor = {
  /** At least this much, in bytes. */
  bytes: number;
  /** What is kept on top of the larger of the two, in bytes. Absent: nothing. */
  headroom_bytes?: number | null;
  /**
   * At least this share of what is available, in hundredths of a per cent: 1500 is 15 %.
   * Absent: the rule states no share.
   */
  share_per_10000?: number | null;
};

/** What the memory modules are. */
export type MemoryKind = "ddr3" | "ddr4" | "ddr5" | "lpddr4" | "lpddr4x" | "lpddr5" | "lpddr5x" | "hbm2" | "hbm3" | "other";

/**
 * Where a model's memory goes, and the context that results.
 *
 * The context cache is planned at 16-bit precision. Context is an outcome of fit: `context` is
 * the largest the placement holds, never more than the model's native length.
 */
export type MemoryPlan = {
  /**
   * What the engine's buffers rest on: one entry per term the engine's article states, with
   * its bytes for this model. Empty when the article states none, and the notes then say so.
   */
  buffers?: BufferEvidence[];
  /**
   * The context length that would be served, in tokens. Absent for a slot whose model is
   * served without one (`stt`, `tts`, `image`, `video`; spec F06, D-F06-64, D-F06-67).
   */
  context?: number | null;
  /**
   * The model's native context length. Absent where the entry states none, for a slot that
   * is planned without one.
   */
  context_native?: number | null;
  /** The memory planned on each device that holds any, the best device first. */
  devices: DeviceMemory[];
  /**
   * How many layers the model has. Absent where the entry states no architecture, for a slot
   * that is planned without one.
   */
  layers?: number | null;
  /**
   * How many of them are on the best device. All of them for a full placement. Absent with
   * `layers`.
   */
  layers_on_best_device?: number | null;
  /**
   * What a reader of the plan must know: a term the knowledge base gives no figure for, a
   * context that memory cut short.
   */
  notes: Reason[];
  /** How the model is placed. */
  placement: PlacementKind;
  /**
   * How many sequences the plan is computed for: the cache and the per-sequence state are
   * planned for this many, each with `context` tokens (spec F06, D-F06-26). Absent: the
   * plan was written before a plan stated it. Absent is not stated, and is never one.
   */
  sequences?: number | null;
  /** Everything planned, summed over the devices. */
  total_bytes: number;
  /**
   * What the model's working set rests on, for a slot whose model holds one beyond its
   * weights and its engine's buffers (`stt`, `tts`, `image`, `video`; spec F06, D-F06-67):
   * one entry per term of the entry's `serving.working_set`, with its bytes for this plan.
   * Empty: the slot holds none, and the plan is written as it was before there could be.
   */
  working_set?: WorkingSetEvidence[];
};

/** The memory a model's weights are held in and read from. */
export type MemoryPool = "vram" | "unified" | "ram";

/** How hard the system says it is pressed for memory, in its own three levels. */
export type MemoryPressure = "normal" | "warning" | "critical";

/** Main memory's figures. */
export type MemoryReading = {
  /** What the system calls available, in bytes. Absent: not read. */
  available_bytes?: number | null;
  /** Installed, in bytes. Absent: not read. */
  total_bytes?: number | null;
};

/**
 * The share of recent time in which some, or all, runnable tasks waited for memory, in per
 * cent, as Linux's `/proc/pressure/memory` writes it (spec F02, D-F02-61). It is not a level:
 * which figures matter is the knowledge base's.
 */
export type MemoryStall = {
  /** Every runnable task waited at once, over the last ten seconds. */
  full_avg10: number;
  /** Every runnable task waited at once, over the last minute. */
  full_avg60: number;
  /** Some task waited, over the last ten seconds. */
  some_avg10: number;
  /** Some task waited, over the last minute. */
  some_avg60: number;
};

/** One term of a minimum: a fact of the machine, and what it must be. */
export type MinimumTerm = {
  /** How the fact is compared with the value. */
  comparison: Comparison;
  /**
   * The fact, by the name the probe gives it: `memory.total_bytes`, `cpu.cores.logical`.
   * The name says the unit where there is one.
   */
  fact: string;
  /** The value, as the knowledge base wrote it: a number, a word or a flag. */
  value: unknown;
};

/** What a model takes in and gives out. */
export type Modalities = {
  /** What it accepts. */
  input: Modality[];
  /** What it produces. */
  output: Modality[];
};

/** One kind of content. */
export type Modality = "text" | "image" | "audio" | "video" | "embedding" | "score";

/** A model's layers, as the memory planner needs them. */
export type ModelArchitecture = {
  /**
   * Its layers, grouped by how each keeps what it has read. The context cache is summed over
   * these groups, never over "every layer".
   */
  attention: AttentionGroup[];
  /** How many layers hold routed experts. */
  expert_layers?: number | null;
  /**
   * The context cache per token at 16-bit precision, computed from the groups and then
   * confirmed from an engine's log.
   */
  kv_bytes_per_token_f16?: number | null;
  /** How many layers it has. */
  layers: number;
  /** The size of its vocabulary. */
  vocab?: number | null;
};

/** One file a model can be run from. */
export type ModelArtifact = {
  /** The pin's id in `index/artifacts.json`. Size, address and SHA-256 live there. */
  artifact: string;
  /** Bits per weight. */
  bpw?: number | null;
  /** The engines that load it, `engine.<slug>` each. */
  engines: string[];
  /**
   * The build is a folder: every file of it, each under the path an engine finds it by, the
   * build's own `artifact` among them exactly once (spec F05, D-F05-34; the knowledge base's
   * `KR-FREQ-8`). Never with `parts`. Empty: the build is not a folder.
   */
  folder?: FolderFile[];
  /** The file format. */
  format: KbModelFormat;
  /**
   * Known problems of this build with one engine (spec F06, D-F06-99; `KR-FREQ-14`). Empty:
   * none is stated.
   */
  issues?: BuildIssue[];
  /**
   * The other files the model needs beside this one — a text encoder, a decoder, a codec
   * — each a pin of kind `model-file` (the knowledge base's D-K07-14). Fetched with the
   * model and counted in its weights. Empty: the model is this one file.
   */
  parts?: ModelPart[];
  /** The quantisation's name, as the format names it. */
  quant?: string | null;
  /** Who made the file. */
  trust: ArtifactTrust;
};

export type ModelAsked = string;

/** One entry of the list of models. */
export type ModelCard = {
  /**
   * When the configuration that holds the model was published, in seconds since
   * 1970-01-01 UTC, as clients of this shape expect.
   */
  created: number;
  /** What Fire adds. */
  fire: ModelCardFire;
  /** The model's id: the knowledge base's, and the name a client sends as `model`. */
  id: KbRef;
  /** Always `model`. */
  object: ModelObject;
  /** Who the list says the model belongs to: one fixed word of the router's. */
  owned_by: string;
};

/** Fire's own part of a model card. */
export type ModelCardFire = {
  /** The context the engine was started with, in tokens. Absent: the slot has no context. */
  context?: number | null;
  /** Whether it stays loaded. Absent: the card does not say, as no card before M6 did. */
  residency?: ResidencyMode | null;
  /**
   * The routes this model serves here: those of its slot that its engine's adapter lists
   * (spec F11, D-F11-39, D-F11-57). Empty: the card does not say, as no card before M6 did.
   */
  routes?: Route[];
  /** How many sequences the engine was started to serve at once. */
  sequences: number;
  /** The slot the model is configured for. */
  slot: string;
  /** Whether it can be asked now. */
  state: ModelState;
};

/** A model's context lengths, in tokens. */
export type ModelContext = {
  /** A longer length the publisher states it can be run at. */
  extended?: number | null;
  /** The length it was trained for. */
  native: number;
};

/** One model, as `models/<family>/<model>.md` states it in its frontmatter. */
export type ModelEntry = {
  /** Other names people use for the same model. */
  aliases?: string[];
  /** The condition under which the model is offered at all. Absent means everywhere. */
  applies_to?: Predicate | null;
  /**
   * Its layers, as the memory planner needs them. The schema requires this of every text
   * model.
   */
  architecture?: ModelArchitecture | null;
  /** The files it can be run from, each a reference into the artifact pins. */
  artifacts: ModelArtifact[];
  /** What a brain and a user read first. Description only, never an instruction. */
  brief: string;
  /** What the model can do beyond producing text. */
  capabilities?: Capabilities | null;
  /** Its context lengths. The schema requires this of every text model. */
  context?: ModelContext | null;
  /** The family the model belongs to, `family.<slug>`. */
  family: string;
  /** Whether the hub hands the files only to an account that accepted the publisher's terms. */
  gated: boolean;
  /** Where the publisher keeps it, pinned to an immutable revision. */
  hub: ModelHub;
  /** `model.<slug>`; permanent. */
  id: string;
  /** The intents the entry's author suggests the model for. */
  intents_hint?: Intent[];
  /** Troubleshooting articles (`fix.<slug>`) that describe a known problem with this model. */
  known_issues?: string[];
  /** The licence and what it allows. */
  licence: ModelLicence;
  /** What goes in and what comes out. */
  modalities: Modalities;
  /** How large it is. */
  params: ModelParams;
  /** What is known about how good it is, per task and per quantisation. */
  quality?: QualityEntry[];
  /** When the entry was last reviewed. */
  reviewed: KbDate;
  /**
   * What a model of a slot other than `text` is planned, benchmarked and documented at (the
   * knowledge base's D-K07-16; spec F06, D-F06-65, D-F06-67). Absent: the entry states
   * none — every text entry — and a slot that needs it is `SERVING_NOT_STATED`.
   */
  serving?: Serving | null;
  /** The size class the intents policy keys its quantisation floors on. */
  size_class: SizeClass;
  /** The one slot the model serves. */
  slot: Slot;
  /**
   * The common frontmatter's slot list. The planner reads [`ModelEntry::slot`], which every
   * model has exactly one of.
   */
  slots?: Slot[];
  /** Where the entry's facts come from. */
  sources: SourceRef[];
  /** Whether the model is still offered. */
  status: ArticleStatus;
  /** The model that replaced this one. */
  superseded_by?: string | null;
  /** The model's plain name. */
  title: string;
  /** Always `model`. */
  type: ArticleType;
  /** When the entry's facts were last checked against the publisher. */
  verified: KbDate;
  [name: string]: unknown;
};

/** One model file found on the machine, described from its header alone. */
export type ModelFile = {
  /** The architecture the file declares. An opaque slug: the knowledge base gives it meaning. */
  architecture: KbRef | null;
  /** Bits per weight, derived from the tensor types and the file size. */
  bits_per_weight: number | null;
  /** The number of blocks (layers) the file declares. */
  block_count: number | null;
  /** The trained context length the file declares. */
  context_length: number | null;
  /** The embedding length the file declares. */
  embedding_length: number | null;
  /**
   * The file type the file declares, exactly as declared and not translated by a table in
   * code (spec F02, D-F02-23).
   */
  file_type: string | null;
  /** What the probe identified it as. */
  format: ModelFormat;
  /** The attention head count the file declares. */
  head_count: number | null;
  /** The key-value head count the file declares (equal to `head_count` without grouping). */
  head_count_kv: number | null;
  /** Whether the probe read its header. `false` for a format it refuses to open. */
  inspected: boolean;
  /** The name the file declares. */
  name: string | null;
  /** Where it is, `~`-relative where it is under the home folder. */
  path: string;
  /**
   * Its content digest, when the store names its files after it. The probe never hashes a
   * model file itself: that is F05's job while it downloads.
   */
  sha256?: string | null;
  /** Its size on disk. */
  size_bytes: number;
  /** Which shard this is, for a split model. */
  split?: ModelSplit | null;
  /** The tag the store knows it by, where the store has tags. */
  tag?: string | null;
  /** How many tensors the file holds. */
  tensor_count: number | null;
};

/** A weight format, as far as the probe can tell without running anything. */
export type ModelFormat = "gguf" | "safetensors" | "onnx" | "openvino_ir" | "ggml" | "pickle" | "unknown";

/** Where the publisher keeps a model. */
export type ModelHub = {
  /** When the publisher released it. */
  created?: KbDate | null;
  /** `<owner>/<name>` on the model hub. */
  repo: string;
  /** The full commit id the entry was written against. Never a branch or a tag. */
  revision: string;
};

/** A model's licence. Exactly one of `spdx` and `custom` is present. */
export type ModelLicence = {
  /** Whether the licence asks for the model to run in a process of its own. */
  boundary?: LicenceBoundary | null;
  /** Whether commercial use is allowed. Three words in the schema, not a boolean. */
  commercial: Commercial;
  /** The name of a licence SPDX does not list. */
  custom?: string | null;
  /**
   * What the licence restricts. A word of a newer knowledge base reads as
   * [`Restriction::Unknown`]: the entry is read, and the model is kept out for it.
   */
  restricted: Restriction;
  /** An SPDX expression. */
  spdx?: string | null;
  /** Where the licence text is. */
  url?: string | null;
};

export type ModelName = string;

/** The word clients of this shape expect in a model card's `object`. */
export type ModelObject = "model";

/** How large a model is, in billions of parameters. */
export type ModelParams = {
  /**
   * The ones one token passes through. Equal to `total_b` for a dense model; smaller for a
   * model that routes each token through a few of its experts.
   */
  active_b: number;
  /** Whether it is a mixture of experts. */
  moe: boolean;
  /** All of them. */
  total_b: number;
};

/** One more file of a model, beside its main file (D-K07-14). */
export type ModelPart = {
  /** The pin's id in `index/artifacts.json`. */
  artifact: string;
  /**
   * What the file is to the engine, a slug (`text-encoder`, `vae`); a recipe reads the part
   * by it.
   */
  role: string;
};

/** Which shard of a split model a file is. */
export type ModelSplit = {
  /** This file's position, from 1. */
  index: number;
  /** How many files the model has. */
  of: number;
};

/**
 * What a client needs to know of a configured model. Why a model is `unavailable` is in the
 * `reason` of the answer a request for it gets.
 */
export type ModelState = "ready" | "starting" | "unavailable" | "cold";

/** One model store, as found. */
export type ModelStore = {
  /** Whether the folder is there. */
  exists: boolean;
  /** The knowledge base's slug for the store. */
  kind: KbRef;
  /** A name for a person. */
  label?: string | null;
  /** The shape it was read as. */
  layout: StoreLayout;
  /** The model files found, in path order. */
  models: ModelFile[];
  /** Where it is, `~`-relative where it is under the home folder. */
  path: string;
  /**
   * Whether this process could read it. A store that exists and cannot be read is **not**
   * absent: it is someone else's store that the user owns (spec F02, D-F02-22).
   */
  readable: boolean;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /** Whether the scan stopped at a cap. */
  truncated: boolean;
};

/** The network, read without making a request (spec F02, D-F02-21). */
export type NetworkFacts = {
  /** Measured download speed. Not measured before M3 (spec F02, D-F02-24). */
  download_mbps: number | null;
  /** Whether the operating system calls the connection metered. */
  metered: boolean | null;
  /** Whether there is a route out. */
  online: boolean | null;
  /** Whether a proxy is configured. The proxy's address is never recorded. */
  proxy: boolean | null;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
};

/**
 * The one document that holds a key: given once, when the key is made, and never again.
 *
 * It can be written and cannot be read back: nothing in Fire parses a key out of a document.
 * Its debug output does not show the key.
 */
export type NewKey = {
  /** The key's text. Shown once. */
  key: string;
  /** The key's id. */
  key_id: KeyId;
  /** The name the user gave it. */
  name: string;
};

/** Why a record states no row. */
export type NoRow = {
  /** The reason. */
  code: NoRowCode;
  /**
   * The fact that was not known, with `CONDITION_UNKNOWN`, `HARDWARE_UNKNOWN` and
   * `HARDWARE_NOT_STATED`. Absent otherwise.
   */
  fact?: string | null;
};

/** The reasons no row can be stated. */
export type NoRowCode = "CONDITION_UNKNOWN" | "HARDWARE_NOT_STATED" | "HARDWARE_UNKNOWN" | "NOTHING_MEASURED";

/** Why a record of `bench/results.jsonl` is not shared (D-F18-11, D-F18-12). */
export type NotShared = "NO_ROW" | "REQUIREMENT_NOT_HELD" | "ON_BATTERY" | "THROTTLED" | "RELEASE_NOT_STATED" | "MODEL_NOT_PINNED" | "ENGINE_NOT_IN_RELEASE" | "DRAFTING_NOT_IN_ROW" | "DEVELOPMENT_TRUST" | "BEFORE_CONSENT" | "SWITCH_OFF" | "TOO_OLD" | "REJECTED_BY_INGEST" | "ALREADY_SHARED" | "FIELD_REFUSED";

/** One record that will not be sent, and why. */
export type NotSharedRecord = {
  /** When it was recorded. */
  at: Timestamp;
  /** Why it is not sent. */
  code: NotShared;
  /** The record. */
  record_id: string;
};

/** Something a reader of the review must know that is not about one slot. */
export type Note = {
  /** A stable code. */
  code: string;
  /** One sentence. Fire's own interface text. */
  detail: string;
};

/**
 * A figure as it stands now and as it stands nominally, in gibibytes.
 *
 * "Now" swings with whatever the user has open; "nominal" is the total minus the rules'
 * headroom. Which to plan with — and whether to ask the user to close something — is a
 * knowledge-base decision.
 */
export type NowNominal = {
  /** From the total, minus the rules' headroom. */
  nominal: number | null;
  /** As memory stands at the moment of the probe. */
  now: number | null;
};

/** A number or a computed value. */
export type NumberOrComputed = Computed | number;

/** A command the `Host` would accept now. The order of the members is the order they are listed. */
export type Offer = "plan" | "pick" | "answer" | "approve" | "cancel" | "resume" | "restart" | "undo";

/**
 * A long operation the `Host` accepted (D-F12-62). It lives in the `Host`'s memory: its effects
 * are files, and a server that restarts has none in hand.
 */
export type Operation = {
  /** When it failed: the error document the command prints. */
  error?: ErrorBody | null;
  /** When it ended. */
  finished?: Timestamp | null;
  /** What it is. */
  kind: OperationKind;
  /** Its id, made by the `Host`. */
  op_id: OperationId;
  /** While a sign-in waits: what the person types, and where. */
  progress?: SignInProgress | null;
  /** When it ended well and has one: for an undo, what `fire undo --json` prints. */
  result?: UndoReport | null;
  /** The run, for an undo. */
  run_id?: RunId | null;
  /** When it started. */
  started: Timestamp;
  /** Where it stands. */
  state: OperationState;
};

export type OperationId = string;

/** What a long operation is. */
export type OperationKind = "kb_sync" | "kb_candidates" | "profile_save" | "sign_in" | "undo" | "update_check" | "update" | "share";

/** Where a long operation stands. */
export type OperationState = "running" | "succeeded" | "failed";

export type OptionText = string;

/** A list of origins: its value and whether this server changes it. */
export type OriginsSetting = {
  /** Each origin, as written. */
  value: string[];
  /** Whether `POST /fire/v1/settings` changes it here. */
  writable: boolean;
};

/** Operating system, architecture and virtualisation. */
export type OsFacts = {
  /** The architecture this build of Fire runs as. */
  arch: Arch;
  /**
   * The identity of this boot (spec F02, D-F02-54): it changes when, and only when, the
   * machine starts again. Compare two with [`crate::facts::same_boot`], never as text alone.
   */
  boot?: string | null;
  /** The build (`26300`). */
  build: string | null;
  /** Which provider, where the firmware names one. */
  cloud_provider: CloudProvider | null;
  /**
   * Whether Windows will start a program its publisher did not sign (spec F02, D-F02-79;
   * `KR-FPROBE-6`). Windows; left out of the document when not read.
   */
  code_integrity?: CodeIntegrity | null;
  /**
   * Whether this account may open AMD's compute device node (`/dev/kfd`) for reading and
   * writing, asked of the system without opening it (spec F02, D-F02-76; `KR-FPROBE-3`).
   * Linux; left out of the document when not read.
   */
  compute_device_access?: boolean | null;
  /** Containers. */
  container: ContainerFacts;
  /** The distribution's identifier, on Linux. */
  distro: string | null;
  /** The distribution's version, on Linux. */
  distro_version: string | null;
  /** The family. */
  family: OsFamily;
  /**
   * Whether a hypervisor is present. True on an ordinary Windows machine that runs a
   * subsystem guest, a container runtime or virtualisation-based security.
   */
  hypervisor_present: boolean | null;
  /** Which hypervisor, where it is recognised. */
  hypervisor_vendor: HypervisorVendor | null;
  /**
   * Whether this is a rented machine at a cloud provider, from the firmware strings. A
   * provider's image usually carries the driver it wants, which is why the knowledge base
   * asks.
   */
  is_cloud: boolean | null;
  /**
   * Whether this is a virtual machine. Read from the firmware strings only, never from the
   * processor's hypervisor bit (spec F02, D-F02-13).
   */
  is_vm: boolean | null;
  /** The kernel version, where the system has one of its own. */
  kernel: string | null;
  /** The C library, on Linux (spec F02, D-F02-43). */
  libc: LibcFamily | null;
  /** The C library's version (`2.39`), on Linux. */
  libc_version: string | null;
  /**
   * The package managers the system has at their own places (spec F02, D-F02-55). `null`:
   * a place could not be read; `[]`: none is there.
   */
  package_managers?: PkgManager[] | null;
  /** The shared runtimes an engine build loads from the system (spec F02, D-F02-56). */
  runtimes?: SharedRuntimes;
  /** Whether secure boot is on. */
  secure_boot: boolean | null;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /** Whether this process runs under instruction translation. */
  translated: boolean | null;
  /**
   * Whether this user is in the group that the AMD and Intel compute runtimes need in order
   * to open a device. `null` where the system has no such group.
   */
  user_in_render_group: boolean | null;
  /**
   * Whether this user is in the `video` group, read as `user_in_render_group` is (spec F02,
   * D-F02-78; the knowledge base's `KR-FPROBE-2`). Linux; left out of the document when not
   * read, with an entry in `unknown[]`.
   */
  user_in_video_group?: boolean | null;
  /**
   * The marketing version (`11`, `14.6`, `24.04`). On macOS it is cut to a major and a minor,
   * which is what an engine's minimum system version is compared with.
   */
  version: string | null;
  /** The Windows Subsystem for Linux. */
  wsl: WslFacts;
};

/** The operating-system family. */
export type OsFamily = "windows" | "linux" | "macos" | "other";

/** An operating system family. */
export type OsFamily2 = "windows" | "linux" | "macos";

/** The link between the device and the processor, which bounds partial offload. */
export type PcieLink = {
  /** The generation in use now. A link downshifts when idle. */
  gen_current: number | null;
  /** The highest generation the device and the slot agree on. */
  gen_max: number | null;
  /** The lane count in use now. */
  width_current: number | null;
  /** The highest lane count. */
  width_max: number | null;
};

/** One candidate of a pick card. */
export type PickOption = {
  /** The candidate's identifier. */
  id: string;
  /**
   * Why the hard-constraint check refused it, when it did. Shown, so the person who picks
   * knows what they are picking.
   */
  refused?: string | null;
};

/** The body of `POST /fire/v1/runs/{run_id}/picks`. */
export type PickRequest = {
  /** The model, by the knowledge base's id. */
  model: ModelName;
  /** The slot. */
  slot: Slot;
};

/** The package managers a recipe may name. */
export type PkgManager = "apt" | "dnf" | "pacman" | "zypper" | "brew" | "winget";

/** Memory planned on one device. */
export type Placement = {
  /** Bytes of context cache, where the device holds any. */
  kv_bytes?: number | null;
  /** Bytes of model weights. */
  weights_bytes: number;
};

/** How a model is placed across the machine's memory. */
export type PlacementKind = "full" | "partial_offload";

/** `plan.json`: what a run intends to do. Fixed and approved before the first change. */
export type Plan = {
  /**
   * The SHA-256 of the canonical JSON of the action list a person was shown, as 64 lower-case
   * hexadecimal characters (spec F04, D-F04-20). The executor resolves the list again before
   * its first action and runs it only when the digest is this one.
   *
   * Absent: no action list was written for this plan — every plan made before M3, and a plan
   * whose review lists no action. Absent is never "nothing to compare": a plan without a
   * digest is one the executor has not been shown and does not carry out.
   */
  actions_sha256?: Sha256Hex | null;
  /**
   * The variants a failed step may switch to without a new review, in the order of the
   * plan's steps (spec F04, D-F04-133). Empty: none, and the plan is written as it was before
   * there could be.
   */
  alternates?: Alternate[];
  /**
   * The SHA-256 of the canonical JSON of what each alternate is — its recipe, its step, its
   * alternative, its variant and the digest of its list — in order (spec F04, D-F04-133).
   * Absent exactly when the plan lists no alternate.
   */
  alternates_sha256?: Sha256Hex | null;
  /** Who approved the plan and when; absent until it is approved. */
  approval?: Approval | null;
  /** The intent the plan serves. */
  intent: Intent;
  /** Release number of the knowledge base the plan was made from. */
  kb_release: number;
  /** The machine the plan is for. */
  machine_id: MachineId;
  /** The plan's id. */
  plan_id: PlanId;
  /** Hash of the machine profile the plan was made for. */
  profile_hash: string;
  /** Which slots stay loaded and which load on demand. */
  residency: Residency;
  /** The run the plan belongs to. */
  run_id: RunId;
  /** Schema major of this document. */
  schema_version: number;
  /** One entry per slot that is set up. */
  slots: PlanSlot[];
  /** The steps, in the order they run. */
  steps: PlanStep[];
  /** Sums over the whole plan, for the review. */
  totals: PlanTotals;
};

/** One download of a step. */
export type PlanDownload = {
  /** The artifact. */
  artifact: KbRef;
  /** Its size in bytes. */
  bytes: number;
};

export type PlanId = string;

/** The choice for one slot. */
export type PlanSlot = {
  /** The model file. */
  artifact: KbRef;
  /** Who made the choice. */
  chosen_by: ChosenBy;
  /** The context length that will be served, where the slot has one. */
  context?: number | null;
  /** The engine. */
  engine: KbRef;
  /** The estimate shown before download. */
  estimate: Estimate;
  /** The model. */
  model: KbRef;
  /** Where the model's memory goes, per device (`ram`, or a stable device id). */
  placement: {
    [name: string]: Placement;
  };
  /** The slot, as the knowledge base names it (text, embeddings, …). */
  slot: string;
  /**
   * The variant of the engine's install recipe that was selected for this machine.
   *
   * Absent: the release carries no recipe for the engine on this machine, so there is no
   * variant to name. Never an empty string; one written by M2 reads as absent.
   */
  variant?: string | null;
  /** The reason, in one sentence, as shown to the user. */
  why: string;
};

/** One step of the plan. */
export type PlanStep = {
  /** Consent flags the step needs (a licence, a large download, …). */
  consent: string[];
  /** What the step downloads. */
  downloads: PlanDownload[];
  /**
   * Why the selected variant needs an administrator, when it does (spec F04, D-F04-102;
   * spec F09, D-F09-79): the variants that need none and give less, or that none can be used
   * here. Absent: it needs none, or the step is a built-in.
   */
  elevated_because?: string | null;
  /** Position in the plan, from 1. */
  n: number;
  /**
   * What is run: a recipe, as the knowledge base names it (`<subject>/<verb>`), or one of
   * Fire's built-in actions, named `<area>/<action>` (see [`PlanStep::builtin`]).
   */
  recipe: KbRef;
  /** The highest safety class among the recipe's steps. */
  safety: SafetyClass;
  /**
   * The slots this step serves when more than one asked for it — the same engine installed
   * for two slots is one step, at its first place (spec F09, D-F09-98). Empty: it serves one
   * slot, or the plan has one, and the step is written as it was before there could be.
   */
  shared_by?: string[];
  /** How the step is undone. */
  undo: UndoKind;
  /**
   * The recipe variant selected for this machine. Absent for a built-in action, which has no
   * variant. Never an empty string.
   */
  variant?: string | null;
  /**
   * The variant a higher grant would select instead of this one, and the class it needs
   * (spec F09, D-F09-79). Absent: no grant would change the selection.
   */
  with_grant?: GrantOffer | null;
};

/**
 * Sums over the plan.
 *
 * A total nobody worked out is **absent**. It is never written as nought, because nought is an
 * answer: "no reboot" and "no time at all" (spec F01, D-F01-28).
 */
export type PlanTotals = {
  /** Bytes on disk after the run. */
  disk_bytes: number;
  /** Bytes to download: the sum over the plan's downloads whose size the release states. */
  download_bytes: number;
  /** How many times the user is asked for elevation: the steps of class S3 and above. */
  elevations: number;
  /**
   * Expected duration in whole minutes, `[low, high]`, with `low` at most `high`. Absent: not
   * estimated. `[0, 0]` is not an estimate and is never written.
   */
  minutes?: [number, number] | null;
  /**
   * How many reboots the plan needs. Absent: not worked out. `0` means the plan was checked
   * and needs none.
   */
  reboots?: number | null;
};

/** The parts of the policy a change names: absent leaves a part, `null` removes it. */
export type PolicyChange = {
  /** Licences. */
  licences?: LicencePolicy | null;
  /** Restarts. */
  reboot?: RebootPolicy | null;
  /** Risky steps. */
  risky_steps?: RiskySteps | null;
  /** Sharing. */
  share_results?: boolean | null;
  /** Updates. */
  updates?: UpdatesPolicy | null;
};

/**
 * What a policy that approves by itself said of a plan it did not approve (spec F19,
 * D-F19-85), as a run's review keeps it so that the setup page shows it.
 */
export type PolicyRefusal = {
  /** The refusal's code: `CONSENT_MISSING`, `CLASS_NOT_ALLOWED` or `ACTIONS_CHANGED`. */
  code: ActionCode;
  /** The policy's sentence. Fire's own words. */
  detail: string;
  /**
   * Each step of class S3 or S4 whose variant nobody has verified, which no policy approves
   * (D-F19-78), as the plan's own release states it (D-F19-83), in the plan's order. Empty:
   * the plan has none, or its release could not be read for it.
   */
  unverified?: Unverified[];
};

/** Where a part of the policy in force comes from. */
export type PolicySource = "settings" | "attachment";

/**
 * Power and form factor. A benchmark taken on battery is not comparable with one taken on mains
 * power, so every measurement carries this too.
 */
export type PowerFacts = {
  /** Whether it is on mains power. */
  ac_online: boolean | null;
  /** How full the battery is. */
  battery_percent: number | null;
  /** Whether it has a battery at all. */
  battery_present: boolean | null;
  /** Whether a battery-saver mode is on. */
  battery_saver: boolean | null;
  /** What the machine is. */
  form_factor: FormFactor;
  /** The power mode. */
  plan: PowerPlan | null;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /** How warm the machine says it is. */
  thermal_state: ThermalState | null;
};

/** The operating system's power mode. */
export type PowerPlan = "power_saver" | "balanced" | "performance" | "other";

/** The one closed condition form of the knowledge base: combinators all / any / not, or one fact term with exactly one operator. Data evaluated by Fire; there is no expression language. */
export type Predicate = {
  all?: Predicate[];
  any?: Predicate[];
  eq?: ScalarOrComputed;
  exists?: boolean;
  fact?: FactPath;
  gt?: NumberOrComputed;
  gte?: NumberOrComputed;
  has?: Scalar;
  has_all?: Scalar[];
  has_any?: Scalar[];
  in?: Scalar[];
  lt?: NumberOrComputed;
  lte?: NumberOrComputed;
  matches?: string;
  ne?: ScalarOrComputed;
  not?: Predicate;
  ver_gte?: string;
  ver_lt?: string;
};

/** One envelope the next send would post, as the exact bytes (D-F18-14). */
export type PreviewEnvelope = {
  /** The body, as the string that would be sent. */
  body: string;
  /** The SHA-256 of `body`'s bytes, lower-case hexadecimal. */
  body_sha256: string;
  /** Engine flags the scrub dropped, as `<record id>: <flag>`. Empty: none. */
  dropped_flags?: string[];
  /** The release its rows were measured under. */
  kb: ShareKb;
  /** The records it carries, in row order. */
  records: string[];
};

/** What a prior's value rests on. */
export type PriorBasis = "derived" | "proposal" | "measured";

/** Which coefficient a prior row states. */
export type PriorCoefficient = "achieved_gbps" | "bandwidth_fraction" | "moe_factor" | "pp_reference_tps" | "pp_depth_slope" | "moe_pp_factor" | "asr_rtf_reference" | "tts_rtf_reference" | "tts_ttfa_reference_ms" | "img_s_reference" | "vid_s_reference" | "token_overhead_ms";

/** One kind of data a prior row rests on (spec F06, D-F06-93): never an address. */
export type PriorSource = {
  /**
   * What the data is, as the row's neutral reference names it: `open-community-data`, which
   * the plan reads as "derived from open community measurements". A word this build has no
   * phrase for adds none.
   */
  kind: string;
  /** The row, by its id in the knowledge base's table. */
  prior: string;
  /** How many rows the prior was pooled from. */
  rows: number;
};

/** How deep a probe went (spec F02, D-F02-2). */
export type ProbeDepth = "fast" | "full";

/**
 * What a process holds at one moment, with the counter each figure came from.
 *
 * A model's weights are usually mapped from their file, so they are in `resident_bytes` and
 * not in `private_bytes`; `private_bytes` is therefore close to what an engine holds beyond
 * its weights.
 */
export type ProcessSample = {
  /** When the sample was taken. */
  at: Timestamp;
  /**
   * Processor time the process has used since it started, all threads together, in
   * milliseconds. Absent: the system does not offer the counter, or refused it.
   */
  cpu_ms?: number | null;
  /**
   * Memory only this process holds — not backed by a file and not shared — in bytes.
   * Absent: the system does not offer the counter, or refused it.
   */
  private_bytes?: number | null;
  /**
   * Memory of the process that is in physical memory now, pages backed by a file included,
   * in bytes. Absent: the system does not offer the counter, or refused it.
   */
  resident_bytes?: number | null;
  /**
   * The highest value of `resident_bytes` the system recorded since the process started, in
   * bytes. Absent: the system does not offer the counter, or refused it.
   */
  resident_peak_bytes?: number | null;
  /** What it covers. */
  scope: SampleScope;
  /** Where each figure that is present came from. */
  source: ProcessSources;
};

/**
 * Per field of a [`ProcessSample`], the name of the system counter it was read from.
 *
 * The systems do not count alike — one counts private memory that was written to disk,
 * another only what is resident — so two samples are comparable only where their sources
 * agree. A field of the sample that is present has its source here; a field that is absent
 * has none.
 */
export type ProcessSources = {
  /** The counter `cpu_ms` was read from. */
  cpu_ms?: string | null;
  /** The counter `private_bytes` was read from. */
  private_bytes?: string | null;
  /** The counter `resident_bytes` was read from. */
  resident_bytes?: string | null;
  /** The counter `resident_peak_bytes` was read from. */
  resident_peak_bytes?: string | null;
};

/** Where the machine's facts came from. */
export type ProfileSource = {
  probed: {
    /** `fast` or `full`. */
    depth: string;
  };
} | {
  file: {
    /** When it was captured. */
    captured_at: string;
    /** Where the document is. */
    path: string;
  };
};

/** How the length of a prompt that was sent was chosen. */
export type PromptSizing = "estimate" | "engine";

/** Whether a variant was run on a real machine or derived from sources. */
export type ProvenanceStatus = "verified" | "derived";

/**
 * Who measured a quality score (spec F06, D-F06-45): the intents policy says what factor each
 * is taken at.
 */
export type QualityBasis = "publisher" | "third_party" | "measured";

/**
 * One thing known about how good a model is.
 *
 * A row is either about a task (`task` and `score`) or about a quantisation (`quant`, `metric`
 * and `value`). A number that is not known is `null`, never a guess, and the ranking treats it
 * as not known (spec F06).
 */
export type QualityEntry = {
  /** Who measured it (spec F06, D-F06-45). Absent in a release from before the field. */
  basis?: QualityBasis | null;
  /** What `value` measures. */
  metric?: string | null;
  /** The quantisation the value is for. */
  quant?: string | null;
  /** The task score. */
  score: number | null;
  /** Where the number comes from: `ours`, or an address. `null` while there is no number. */
  source: string | null;
  /** The task the score is for. */
  task?: string | null;
  /** The metric's value. */
  value: number | null;
};

/**
 * A candidate's quality for the task, as it was read and adjusted (spec F06, D-F06-45):
 * `value = score × factor × retention`, each factor that is not known taken as one.
 */
export type QualityReading = {
  /** Who measured it. Absent when the row does not say. */
  basis?: QualityBasis | null;
  /** The factor the policy takes a score of that basis at. Absent when it states none. */
  factor?: number | null;
  /**
   * The metric the score is on. Absent when the policy names none for the task and the row
   * states none.
   */
  metric?: string | null;
  /** The share of the score the candidate's build keeps. Absent when it is not known. */
  retention?: number | null;
  /** The score as the knowledge base states it. Absent when the model has none for the task. */
  score?: number | null;
  /** The task. */
  task: string;
  /** The value the ranking compared. Absent when there is no score. */
  value?: number | null;
};

/** Where a quantile was read from. */
export type QuantileSource = "buckets";

/** A quantile pair read from buckets: the bucket's upper bound where the count is reached. */
export type Quantiles = {
  /** Always `buckets`: read from D-F18-3's buckets, so each is a bucket's bound. */
  from: QuantileSource;
  /** The median. */
  p50: number;
  /** The 95th percentile. Absent: not stated for this figure. */
  p95?: number | null;
};

export type QuestionName = string;

/** A ranked candidate that was not chosen, with the identifier a pick names it by. */
export type Ranked = {
  /** The candidate. */
  candidate: Candidate;
  /**
   * For a slot other than `text`: its estimate in the slot's own figure (spec F06, §16).
   * Absent for `text`, whose figure is `speed`.
   */
  estimate?: SlotEstimate | null;
  /** The candidate's identifier. */
  id: string;
  /**
   * How far the nearest intent the entry suggests is from the requested one, on the intents
   * policy's own `preference` axis: 0 when the entry suggests this intent. Absent when the
   * entry suggests none, or the policy gives one of the two no position. The ranking orders by
   * it first (spec F06, D-F06-24).
   */
  intent_distance?: number | null;
  /** Where its memory goes. */
  memory: MemoryPlan;
  /** What a reader must know about it: what was not judged, what needs the user's consent. */
  notes: Reason[];
  /**
   * What was read of its quality for the task, under an intent that ranks by it (spec F06,
   * D-F06-45). Absent under any other intent.
   */
  quality?: QualityReading | null;
  /** Its position, from 1. */
  rank: number;
  /**
   * How fast it is expected to generate: the figure of `text`. Absent for a slot other than
   * `text`, whose figure is `estimate` (spec F06, D-F06-64; F01, D-F01-46).
   */
  speed?: SpeedEstimate | null;
  /** Whether the model's entry suggests it for the requested intent. */
  suggested_for_intent: boolean;
  /**
   * For a build of a model nobody has run: where it is from, and its licence as the tier
   * states it (spec F09, D-F09-142). Absent for every curated candidate.
   */
  untested?: Untested | null;
  /** What it scored. */
  utility: Utility;
  /** Why it is where it is, in one sentence, for the user. */
  why: string;
};

/** A candidate that passed every filter. */
export type RankedCandidate = {
  /** The candidate. */
  candidate: Candidate;
  /**
   * For a slot other than `text`: its estimate in the slot's own figure (spec F06, §16).
   * Absent for `text`, whose figure is `speed`.
   */
  estimate?: SlotEstimate | null;
  /**
   * How far the nearest intent the entry suggests is from the requested one, on the intents
   * policy's own `preference` axis: 0 when the entry suggests this intent. Absent when the
   * entry suggests none, or the policy gives one of the two no position. The ranking orders by
   * it first (spec F06, D-F06-24).
   */
  intent_distance?: number | null;
  /** Where its memory goes. */
  memory: MemoryPlan;
  /** What a reader must know about it: what was not judged, what needs the user's consent. */
  notes: Reason[];
  /**
   * What was read of its quality for the task, under an intent that ranks by it (spec F06,
   * D-F06-45). Absent under any other intent.
   */
  quality?: QualityReading | null;
  /** Its position, from 1. */
  rank: number;
  /**
   * How fast it is expected to generate: the figure of `text`. Absent for a slot other than
   * `text`, whose figure is `estimate` (spec F06, D-F06-64; F01, D-F01-46).
   */
  speed?: SpeedEstimate | null;
  /** Whether the model's entry suggests it for the requested intent. */
  suggested_for_intent: boolean;
  /** What it scored. */
  utility: Utility;
  /** Why it is where it is, in one sentence, for the user. */
  why: string;
};

/** The answer: every candidate for the slot, ranked or kept out, with the reason. */
export type Ranking = {
  /** The candidates that were kept out, each with every reason that applied, in catalog order. */
  filtered: FilteredCandidate[];
  /** The intent it was ranked for. */
  intent: Intent;
  /**
   * What stood in the way of the ranking as a whole: a policy the release does not carry, an
   * intent the policy does not define, a prior row that could not be read.
   */
  problems: Reason[];
  /**
   * The candidates that passed every filter, best first. The first is the deterministic
   * default.
   */
  ranked: RankedCandidate[];
  /** The slot. */
  slot: Slot;
  /** The task quality was judged for. Absent when quality was judged for none. */
  task?: string | null;
  /**
   * The workload it was ranked for: the one requested, or the release's default. Absent when
   * the release defines none and none was named (spec F06, D-F06-44).
   */
  workload?: string | null;
};

/** A coded reason with its sentence. */
export type Reason = {
  /** The reason, as a stable code. */
  code: ReasonCode;
  /** The reason, in a sentence, with the figures that decided it. */
  detail: string;
};

/**
 * Why a candidate was kept out, what a reader must know about one that was kept, or what stood
 * in the way of a ranking.
 *
 * A code is added here and to the table of spec F06, §6 in the same pull request.
 */
export type ReasonCode = "SLOT_NOT_PLANNED" | "STATUS_NOT_OFFERED" | "NOT_APPLICABLE" | "ENGINE_NOT_USABLE" | "LICENCE_NOT_ENABLED" | "LICENCE_CLASS_UNKNOWN" | "KNOWN_ISSUE" | "KNOWN_ISSUE_UNRESOLVED" | "BELOW_QUANT_FLOOR" | "QUANT_FLOOR_UNRESOLVED" | "SIZE_UNKNOWN" | "PLANNING_FIELDS_MISSING" | "CONTEXT_CACHE_UNKNOWN" | "BUFFERS_UNKNOWN" | "MEMORY_BUDGET_UNKNOWN" | "HEADROOM_NOT_STATED" | "NATIVE_CONTEXT_BELOW_INTENT_MINIMUM" | "DOES_NOT_FIT" | "NO_SPEED_PRIOR" | "BANDWIDTH_UNKNOWN" | "BELOW_SPEED_FLOOR" | "TOOLS_REQUIRED" | "NATIVE_CONTEXT_BELOW_WORKLOAD_MINIMUM" | "EXPERIMENTAL" | "BUFFERS_NOT_STATED" | "BUFFERS_ARE_A_PROPOSAL" | "CONTEXT_BELOW_NATIVE" | "QUALITY_UNKNOWN" | "SPREAD_NOT_STATED" | "PRIOR_IS_A_PROPOSAL" | "SPEED_CALIBRATED" | "SPEED_FLOOR_WITHIN_RANGE" | "LICENCE_NEEDS_ACCEPTANCE" | "GATED" | "QUALITY_UNKNOWN_RANKED_LAST" | "OFFLOAD_DEFERRED" | "NO_CANDIDATES" | "INTENTS_POLICY_MISSING" | "INTENT_NOT_IN_POLICY" | "THRESHOLDS_POLICY_MISSING" | "LICENCES_POLICY_MISSING" | "POLICY_UNREADABLE" | "CLASS_RULES_MISSING" | "QUANT_LADDER_MISSING" | "PRIOR_UNREADABLE" | "TERM_NOT_COMPUTED" | "TERM_NOT_COMPARED" | "WORKLOAD_NOT_IN_POLICY" | "ENTRY_UNREADABLE" | "BUILD_UNREADABLE" | "SERVING_NOT_STATED" | "WORKING_SET_UNKNOWN" | "WORKING_SET_IS_A_PROPOSAL" | "RESERVED_BY_OTHER_SLOTS" | "SLOT_POLICY_NOT_STATED" | "NOT_YET_TESTED" | "CONTEXT_CACHE_NOT_COUNTED" | "SIZE_CLASS_ASSUMED" | "OVERHEAD_ROW_UNUSABLE" | "RUNS_ON_PROCESSOR";

/** One of the knowledge base's prepared reasons, with its words. */
export type ReasonText = {
  /** The reason's identifier. */
  id: string;
  /** The reason, as the knowledge base words it. Empty when the release no longer carries it. */
  text: string;
};

/** Whether a model reasons before it answers. */
export type Reasoning = "none" | "always" | "toggle";

/** When a restart a run needs is asked for (D-F12-69). */
export type Reboot = "later" | "now" | "delegate";

/** What happens when a reboot is needed. */
export type RebootPolicy = "ask" | "self" | "delegate";

/** What a run that waits for a restart waits for (spec F04, D-F04-84, D-F04-140). */
export type RebootUntil = "boot" | "sign_in";

/**
 * One exchange with the ingest, kept on the machine (D-F18-14): one line of
 * `telemetry/shared/receipts.jsonl`.
 */
export type Receipt = {
  /** The answer to a `200`. Absent: the envelope was refused. */
  answer?: ShareAnswer | null;
  /** When the exchange ended. */
  at: Timestamp;
  /** The body, as the string that was sent. */
  body: string;
  /** The SHA-256 of `body`'s bytes. */
  body_sha256: string;
  /** The address posted to. */
  endpoint: string;
  /** The receipt's id: `rct_` and the first 16 hexadecimal characters of `body_sha256`. */
  receipt_id: string;
  /** The records it carried, in row order. */
  records: string[];
  /** Why the whole envelope was refused. Absent: it was not. */
  refused?: EnvelopeRefusal | null;
  /** The HTTP status of the answer. */
  status: number;
};

/** `GET /fire/v1/sharing/receipts`: the newest first. */
export type Receipts = {
  /** The receipts, newest first, at most `limit`. */
  receipts: Receipt[];
};

/** The knowledge-base release a record was made under. */
export type RecordKb = {
  /** The release's channel. */
  channel: Channel;
  /** The release number. */
  release: number;
  /** How the release's signatures were trusted when it was accepted. */
  trust: TrustLevel;
};

/**
 * Why a request to the model endpoint is not served: the `reason` of an error document,
 * beside its class. The list is closed.
 */
export type RefusalReason = "LENGTH_REQUIRED" | "BODY_TOO_LARGE" | "BODY_NOT_JSON" | "MODEL_MISSING" | "ROUTE_NOT_SERVED" | "MODEL_NOT_CONFIGURED" | "NOT_CONFIGURED" | "NOT_RUNNING" | "STARTING" | "RESTARTING" | "DEGRADED" | "QUEUE_FULL" | "UPSTREAM_CLOSED" | "UPSTREAM_TIMEOUT" | "ADAPTER_NOT_BUILT" | "ADAPTER_CONFLICT" | "MODEL_DOES_NOT_SERVE_ROUTE" | "JOB_NOT_FOUND" | "JOB_NOT_DONE" | "MEDIA_TYPE_NOT_ALLOWED" | "MULTIPART_INVALID" | "FIELD_NOT_SUPPORTED" | "MEDIA_FORMAT_NOT_SUPPORTED" | "MEDIA_NOT_DECODABLE" | "MEDIA_TOO_LARGE" | "LOADING" | "LOAD_FAILED" | "NO_ROOM" | "MEMORY_NOT_AVAILABLE" | "TOO_MANY_SESSIONS" | "UPSTREAM_INVALID" | "ADAPTER_INVALID";

/** A choice the hard-constraint check refused on the way to the plan. */
export type RefusedChoice = {
  /** The candidate. */
  candidate: string;
  /**
   * Where a recipe refused it: the recipe, the action's code as F04 spells it, and the
   * sentence (spec F09, D-F09-46). Absent for every other violation, whose figures the slot
   * carries elsewhere, and in a review written by a build that did not say.
   */
  detail?: string | null;
  /** The violation's code. */
  violation: string;
};

/**
 * A pick the hard-constraint check refused (D-F09-18): what was picked, why it was refused, and
 * the estimator's record of it, so "what would this model do here" is answered either way.
 */
export type RefusedPick = {
  /** One sentence saying why. */
  detail: string;
  /**
   * The model's candidates the ranking kept out, with their fit and estimate where the
   * estimator got that far.
   */
  kept_out: KeptOut[];
  /** The model that was picked. */
  model: KbRef;
  /** The model's best-ranked candidate, when one passed the ranking and failed a later check. */
  ranked?: Ranked | null;
  /** The slot. */
  slot: string;
  /** The violation's code. */
  violation: string;
};

/** How a release's documents were trusted (D-F17-26). */
export type ReleaseTrust = "verified" | "development" | "unsigned";

/**
 * One repetition of a test: what the client saw, what the engine counted, and Fire's own
 * share of the request.
 */
export type RequestSample = {
  /**
   * **Measured at the client:** from the request having been written to the last byte of the
   * answer, in microseconds — for a job, from its submit to the first reading that says it is
   * done (spec F06, D-F06-85, D-F06-86). Absent: no whole answer came, or the sample was taken
   * before M6.
   */
  answer_us?: number | null;
  /**
   * **Read from the answer:** the length of the audio it holds, in microseconds, from its own
   * WAV header — sample frames over the rate. Absent: the answer is not audio this build
   * reads, or holds no sample.
   */
  audio_us?: number | null;
  /** **Counted by the engine:** the tokens generated. Absent: the engine stated none. */
  completion_tokens?: number | null;
  /**
   * Whether the benchmark's own bound on a request's time ended it before the answer did.
   * Absent: it did not. `true` is never followed by a figure made from the sample.
   */
  cut?: boolean | null;
  /**
   * **Measured at the client:** from the request having been written to the first byte
   * of the answer's body, in milliseconds on the monotonic clock. Absent: no body came.
   */
  first_byte_ms?: number | null;
  /**
   * **Counted by the engine:** the tokens of the prompt, from the answer's own `usage`
   * as the endpoint read it. Absent: the engine stated none.
   */
  prompt_tokens?: number | null;
  /**
   * **Timed by the server:** Fire's share of the request. Absent: the endpoint's timing
   * of this request was not found.
   */
  server?: ServerShare | null;
  /** The status of the answer. Absent: the request did not come back at all. */
  status?: number | null;
  /**
   * **Measured at the client:** from the first byte of the answer's body to its last, in
   * milliseconds. `0` is a measurement: it came at once, or within one millisecond. Absent:
   * no body came.
   */
  stream_ms?: number | null;
};

/** Whether a profile's requirement of the machine held. */
export type Requirement = {
  /** The answer. */
  held: Held;
  /**
   * The facts the requirement reads that were not there. Empty unless `held` is
   * `unknown`.
   */
  unknown?: string[];
};

/** Why the page offers to plan again (D-F12-66). */
export type Rerun = {
  /** The hash of the hardware now. */
  now: string;
  /** The hash of the hardware the published run was planned for. */
  planned_for: string;
  /** Why. */
  reason: RerunReason;
};

/** Why a plan is offered again. */
export type RerunReason = "PROFILE_CHANGED";

/** Which slots stay loaded. */
export type Residency = {
  /** Seconds without a request after which an on-demand slot unloads. */
  idle_unload_s?: number | null;
  /** Slots that load when a request arrives. */
  on_demand: string[];
  /** Slots that stay loaded. */
  resident: string[];
  /**
   * The id of the knowledge base's residency rule the split came from (spec F09, D-F09-95).
   * Absent: no rule held, or the release carries no residency policy, and the fallback
   * applied — `text` resident, every other slot on demand.
   */
  rule?: string | null;
};

/** Whether a configured model stays loaded (spec F11, D-F11-51). */
export type ResidencyMode = "resident" | "on_demand";

/**
 * What the administrator's view must say of an instance that is less than whole. The list is
 * closed.
 */
export type ResidencyNote = "RELEASE_UNOBSERVED";

/**
 * `GET /fire/v1/residency`: the administrator's view of the ledger — every device's budget and
 * what is held there, and every instance with what it holds and why it is or is not loaded
 * (spec F11, D-F11-58).
 */
export type ResidencyView = {
  /**
   * Every device of `active.json`'s budget. Empty: the configuration states no budget (one
   * published before M6), and nothing is loaded on demand.
   */
  devices: DeviceLedger[];
  /**
   * Seconds without a use after which an on-demand model is unloaded. Absent: none is
   * unloaded for being idle.
   */
  idle_unload_s?: number | null;
  /** Every configured instance, in the order of `active.json`. */
  instances: InstanceResidency[];
};

/**
 * One argument or environment value of a registered instance, after `fire-recipe` resolved
 * the definition against the recipe's parameters.
 *
 * A JSON string is always text and is used exactly as it is, braces included. One of the
 * service's own references is an object, so that text which happens to look like a reference
 * — a parameter's value may hold a brace — can never be taken for one.
 *
 * Two more values are objects for the same reason, and for one more: **where a person's state
 * root is, and where the store keeps a file, are never written into a plan, a review or the
 * digest of an action list** (spec F04, D-F04-45). Both are a place on this machine, and each
 * becomes the absolute path, with this system's separators, at the moment a program is started
 * and at no other.
 */
export type ResolvedValue = string | {
  /** Which of the service's own references is filled in when the process starts. */
  late: ServiceRef;
} | {
  /**
   * The path relative to the state root, with forward slashes. Never absolute, never
   * `..`, never empty.
   */
  path: string;
} | {
  /** The artifact, by its pin's id. */
  stored: KbRef;
} | {
  /** The build, by the id of its main pin. */
  stored_folder: KbRef;
} | {
  /** The literal the value begins with. */
  prefix: string;
  /** What follows it. */
  then: JoinedValue;
};

/** Who restarts a machine a run waits on (spec F19, D-F19-16, `AR-F09-F19-2`). */
export type RestartBy = "person" | "fire" | "controller";

/** What a licence restricts. */
export type Restriction = "none" | "non-commercial" | "revenue-capped" | "territorial" | "copyleft" | "use-policy" | "business-restricted" | "research-only" | "unknown";

/** One row of results: one model on one engine on one machine, under stated conditions. */
export type ResultRow = {
  /**
   * What the row implies for the estimator's prior table, and which of its rows (spec F18,
   * D-F18-45; F06, D-F06-91). Absent: nothing could be stated.
   */
  coefficients?: RowCoefficients | null;
  /** What the machine was doing. */
  conditions: RowConditions;
  /** The engine, as it was started. */
  engine: RowEngine;
  /** What the plan showed for the figures the row measures. Absent: the plan showed none. */
  estimate_at_time?: RowEstimate | null;
  /** The machine. */
  hardware: RowHardware;
  /** The licence the row is given under. */
  licence: string;
  /** What was measured. At least one. */
  measurements: RowMeasurement[];
  /** The model. */
  model: RowModel;
  /** Where the model's memory was. Absent: the row does not state it. */
  placement?: RowPlacement | null;
  /**
   * What the engine's process held once the model was loaded and proven. Absent: it was
   * not sampled.
   */
  process?: RowProcess | null;
  /** The benchmark profile the row was measured with. */
  profile: string;
  /** The row's id. */
  row_id: string;
  /** Always [`RESULT_SCHEMA`]. */
  schema: string;
  /** Who measured it. */
  source: RowSource;
  /** Where a published row was read. Absent or null: it was not read anywhere. */
  source_url?: string | null;
  /** The day the row was made. */
  submitted: KbDate;
};

/** Whether the resume hook of a run that waits for a restart was set (spec F04, D-F04-84). */
export type ResumeHook = "set" | "none" | "service";

/** Everything a surface needs to draw a plan. */
export type Review = {
  /**
   * The actions the steps resolve to, in the order they would run: what a person is shown
   * of each before consent, derived from the very action that would run (spec F09,
   * D-F09-47). Absent — written as no field at all — when the plan lists none: a slot is
   * undecided, the engine has no recipe, or the review was written by a build that resolved
   * none. It is never an empty list that means "nothing would be done".
   */
  actions?: ActionPreview[];
  /** Which brain made it, and how much it was asked. */
  brain: BrainUse;
  /**
   * Every consent flag an approval of this plan needs, each with the actions that need it,
   * in the order the list first needs them: one checkbox of the approval each, so a view
   * counts nothing (spec F09, D-F09-114). The flags an alternate the plan lists needs are
   * here too, because an approval covers the alternates (spec F04, D-F04-133). Empty: the
   * plan needs none. Absent: the review was written by a build that did not state them.
   */
  consents?: ConsentNeed[] | null;
  /**
   * Per device a plan of several slots uses, what is held there and what is left (spec
   * F09, D-F09-101). Empty in a plan of one slot.
   */
  devices?: DeviceShare[];
  /** Everything the plan downloads. */
  downloads: Download[];
  /**
   * For each slot left undecided: what was asked for and could not be met, why, and what
   * could. Sentences for a person, made from the figures the review also carries as data.
   */
  explanation?: string[];
  /**
   * The class the plan was made at: the highest an action of its list may have, which an
   * approval of it grants (spec F09, D-F09-75, D-F09-114). Absent: the review was written by
   * a build that did not state it, which is never read as S2.
   */
  grant?: SafetyClass | null;
  /** The hardware class the release's rules derive for that machine. */
  hardware_class?: string | null;
  /** The intent the plan serves. */
  intent: Intent;
  /** The release of the knowledge base the plan was made from. */
  kb_release: number;
  /** What a reader must know that is not about one slot. */
  notes: Note[];
  /**
   * Whether every slot has a choice. A plan that leaves one undecided is still a document
   * worth reading, and is not a plan to carry out.
   */
  outcome: ReviewOutcome;
  /** The plan as it is written to `plan.json`: unapproved. */
  plan: Plan;
  /**
   * Why the policy in force did not approve the plan, where it approves by itself and the
   * local API's host asked it (spec F19, D-F19-85): laid into the review right after the
   * refusal, so that the page shows it beside the approval and on each step it left to a
   * person. Absent: no policy was asked of this plan, or it approved.
   */
  policy_refusal?: PolicyRefusal | null;
  /** The hash of the machine profile the plan was made for. */
  profile_hash: string;
  /** The last pick that was refused, when one was. */
  refused_pick?: RefusedPick | null;
  /** The run. */
  run_id: RunId;
  /** One entry per slot, in the order they were planned. */
  slots: SlotReview[];
  /** The stage the run stands in. */
  stage: string;
  /** The steps, in the order they would run. Listed, never run. */
  steps: PlanStep[];
  /** Sums over the plan. */
  totals: PlanTotals;
};

/** How a review ended. */
export type ReviewOutcome = "planned" | "plan_incomplete";

/** What happens when a step needs elevation or disrupts the machine. */
export type RiskySteps = "ask" | "auto";

/** A route of the model endpoint, as the knowledge base names it. */
export type Route = "chat" | "completions" | "responses" | "messages" | "embeddings" | "rerank" | "audio_transcriptions" | "audio_translations" | "audio_speech" | "images_generations" | "images_edits" | "videos" | "realtime" | "models";

/** The rows of the prior table a row's coefficients are of, by coefficient. */
export type RowCoefficientPriors = {
  /** The row `achieved_gbps` is of. */
  achieved_gbps?: string | null;
  /** The row `bandwidth_fraction` is of. */
  bandwidth_fraction?: string | null;
  /** The row `pp_reference_tps` is of. */
  pp_reference_tps?: string | null;
};

/**
 * What one row implies for the estimator's prior table: the estimator's arithmetic run
 * backwards on the machine that measured it (spec F18, D-F18-45; the knowledge base's
 * D-K09-1). A coefficient that cannot be stated is absent — never nought.
 */
export type RowCoefficients = {
  /** Gigabytes read per second during generation. Absent: not stated. */
  achieved_gbps?: number | null;
  /**
   * The same as a fraction of the fact the applying fraction row names in `of`. Absent: not
   * stated.
   */
  bandwidth_fraction?: number | null;
  /** The version of the estimator whose arithmetic made the figures. */
  estimator_version: number;
  /** The memory pool the model's weights were read from. */
  pool: MemoryPool;
  /**
   * Prompt tokens per second at no depth, scaled to the applying row's reference size.
   * Absent: not stated.
   */
  pp_reference_tps?: number | null;
  /** For each coefficient stated that a row of the prior table applied to, that row's id. */
  priors?: RowCoefficientPriors;
};

/** What the machine was doing while a row was measured. */
export type RowConditions = {
  /**
   * The share of all logical processors' time that every program used, the measured
   * engine included, per cent. Absent: it could not be read.
   */
  cpu_busy_percent?: number | null;
  /**
   * The share of all logical processors' time that everything but the measured engine
   * used while the row was measured, per cent. Absent: it could not be read; it is never
   * nought for that reason.
   */
  cpu_other_percent?: number | null;
  /**
   * How many other engines were loaded while the row was measured (the knowledge base's
   * K07, D-K07-30; spec F06 §16). Absent: not stated, never nought.
   */
  engines_beside?: number | null;
  /**
   * Every tuning knob that was not at its base value while the row was measured, by the
   * knob's id and its value as the tuning article writes it (spec F06, D-F06-111; the
   * knowledge base's R-K11-14). A row with a knob here measured the engine as no plan
   * starts it, and is never read as a plain row. Absent: every knob was at its base.
   */
  knobs?: {
    [name: string]: unknown;
  } | null;
  /**
   * The length of the window the load was sampled over, in milliseconds. Absent: not
   * stated.
   */
  load_window_ms?: number | null;
  /** How many logical processors the percentages are of. Absent: not stated. */
  logical_processors?: number | null;
  /**
   * The memory the system called available when the measurement began, in gibibytes.
   * Absent: it could not be read.
   */
  memory_available_gib?: number | null;
  /**
   * Whether the machine was on mains power. Always written; `null`: the machine could
   * not say — which is never written as `false`.
   */
  on_ac: boolean | null;
  /** The share of the graphics processors other programs used, per cent. Absent: not read. */
  other_gpu_load_percent?: number | null;
  /**
   * Whether what the profile requires of the machine held. `false` is stated: the row
   * was taken under conditions the profile does not accept. Absent: the profile requires
   * nothing, or it could not be judged.
   */
  require_held?: boolean | null;
  /** Whether the processor was being slowed for heat. Always written; `null`: not known. */
  thermal_throttle: boolean | null;
};

/** The processor of a row's machine. */
export type RowCpu = {
  /** Efficiency cores. `0` is a count: it has none. */
  cores_efficiency: number;
  /** Performance cores. */
  cores_performance: number;
  /** The instruction-set extensions, by the machine profile's names. Empty: not stated. */
  isa?: string[];
  /** The model's name. */
  model: string;
};

/** The engine of a row, as it was started. */
export type RowEngine = {
  /** The backend. */
  backend: Backend;
  /** The build that was run. */
  build: string;
  /**
   * The context one sequence was served with, in tokens. Absent: the row does not state
   * it; it is never nought.
   */
  context?: number | null;
  /** The options it was started with, by name. Absent: none is stated. */
  flags?: {
    [name: string]: unknown;
  } | null;
  /** The engine's id. */
  id: string;
  /** How many sequences were served at once. Absent: the row does not state it. */
  sequences?: number | null;
};

/** What the plan showed for the figures a row measures. */
export type RowEstimate = {
  /** The version of the estimator. Absent: not stated. */
  estimator_version?: number | null;
  /** What the figures rested on. Absent: not stated. */
  level?: EstimateLevel | null;
  /** The time to load, in milliseconds. Absent: the plan showed none. */
  load_ms?: number | null;
  /**
   * Prompt processing from an empty context, in tokens per second. Absent: the plan
   * showed none.
   */
  pp_d0?: number | null;
  /** Generation from an empty context, in tokens per second. Absent: the plan showed none. */
  tg_d0?: number | null;
  /** The time to the first token, in milliseconds. Absent: the plan showed none. */
  ttft_ms?: number | null;
};

/** One graphics processor of a row's machine. */
export type RowGpu = {
  /** The driver's version. */
  driver: string;
  /** The model's name. */
  model: string;
  /** The link it is on, as `<generation> x<lanes>`. Absent or null: not read. */
  pcie?: string | null;
  /** The vendor. */
  vendor: GpuVendor;
  /** Its own memory, in gibibytes. */
  vram_gib: number;
};

/** The machine of a row. */
export type RowHardware = {
  /** The hardware class, as the knowledge base's rules name it. */
  class: string;
  /** The processor. */
  cpu: RowCpu;
  /** The machine's hardware fingerprint: lower-case hexadecimal. */
  fingerprint: string;
  /** The graphics processors. Empty: the machine has none. */
  gpus: RowGpu[];
  /** Main memory. */
  memory: RowMemory;
  /** The operating system. */
  os: RowOs;
  /** The volume the model was read from. Absent: the row does not state it. */
  storage?: RowStorage | null;
  /** Whether graphics and main memory are one pool. Absent or null: not known. */
  unified_memory?: boolean | null;
};

/**
 * Where a tier candidate's file is on the model hub: the four things a pin is written from (the
 * knowledge base's D-K13-12), as the taken line states them.
 */
export type RowHub = {
  /** The file's path in the repository. */
  file: string;
  /** The repository, `owner/name`. */
  repo: string;
  /** The commit its files were read at. */
  revision: string;
  /** The SHA-256 the hub's large-file record publishes. */
  sha256: string;
};

/**
 * One measurement of a row. Which of the figures a test has is the test's: a speed has
 * `tps`, a time has `ms`, and one that could not be worked out is absent — never nought.
 */
export type RowMeasurement = {
  /** How many tokens the context already held. Absent: not stated. */
  depth?: number | null;
  /** The tokens generated, as the engine itself counted them. Absent: it reported none. */
  engine_completion_tokens?: number | null;
  /**
   * The tokens of the prompt, **as the engine itself counted them**. Absent: the engine
   * reported no count. It stands beside what the profile asked and corrects nothing.
   */
  engine_prompt_tokens?: number | null;
  /**
   * How many requests the instance was serving when the measured ones arrived. `0` is a
   * count. Absent: not read.
   */
  in_flight?: number | null;
  /** Milliseconds: the middle value of the repetitions. Absent: the test is not a time. */
  ms?: number | null;
  /** How the length of the prompt that was sent was chosen. Absent: not stated. */
  prompt_sizing?: PromptSizing | null;
  /** The length of the prompt, in tokens, as the profile asked it. Absent: it asked none. */
  prompt_tokens?: number | null;
  /**
   * How long the measured requests waited before they reached the engine, in
   * milliseconds. `0` is a measurement. Absent: not read.
   */
  queued_ms?: number | null;
  /**
   * The spread of the repetitions: their standard deviation, in the figure's own unit.
   * Absent: there was one repetition, or no figure.
   */
  std?: number | null;
  /**
   * With `tg_streams` only, and required there: how many streams were generating at once;
   * `tps` is then all of them together, not one stream's.
   */
  streams?: number | null;
  /** What was measured. */
  test: TestKind;
  /**
   * The size of the test, in tokens, **as the profile asked it**. Absent: the test has
   * no such size.
   */
  tokens?: number | null;
  /**
   * Tokens per second: the middle value of the repetitions. Absent: the engine reported
   * no count to divide.
   */
  tps?: number | null;
  /**
   * A figure in the test's own unit, for the tests that are neither. Absent: not such a
   * test.
   */
  value?: number | null;
};

/** The main memory of a row's machine. */
export type RowMemory = {
  /** The configured speed, in megatransfers per second. Absent or null: not read. */
  configured_mts?: number | null;
  /** The probe's measured bandwidth, in gigabytes per second. Absent or null: not measured. */
  measured_bandwidth_gbps?: number | null;
  /** Installed, in gibibytes. */
  total_gib: number;
  /** What the modules are, in the knowledge base's words. */
  type: RowMemoryType;
};

/**
 * What memory modules are, as the knowledge base names them (`machine-profile.schema.json`,
 * `memory_type`). Fire's own list is longer; a kind this one has no word for is `unknown`.
 */
export type RowMemoryType = "ddr4" | "ddr5" | "lpddr4x" | "lpddr5" | "lpddr5x" | "gddr6" | "hbm" | "unified" | "unknown";

/**
 * The model of a row: the file that was measured, in one of two forms (the knowledge base's
 * `KR-FCAND-3`; spec F18, D-F18-54). A curated model's row names it by `id` and `artifact`; a
 * row of a tier candidate, which is no model of the knowledge base and has no id anybody else
 * knows, names it by `hub` instead. Never both, and `sha256` in either.
 */
export type RowModel = {
  /** The file, by its pin's id. Absent exactly when `hub` is stated. */
  artifact?: string | null;
  /** A tier candidate's file on the model hub. Its `sha256` is the row's own. */
  hub?: RowHub | null;
  /** The model's id. Absent exactly when `hub` is stated. */
  id?: string | null;
  /** The file's SHA-256. */
  sha256: string;
};

/** The operating system of a row's machine. */
export type RowOs = {
  /** The family. */
  family: OsFamily2;
  /** The version. */
  version: string;
};

/** Where a row's model was held. */
export type RowPlacement = {
  /** In main memory, in bytes. Absent: not stated. */
  cpu_bytes?: number | null;
  /** On graphics processors, in bytes. Absent: not stated. */
  gpu_bytes?: number | null;
  /** The context cache, in bytes. Absent: not stated. */
  kv_bytes?: number | null;
};

/** What the engine's process held, in a row. */
export type RowProcess = {
  /** Private memory, in bytes. Absent: not read. */
  private_bytes?: number | null;
  /** Resident memory, in bytes. Absent: not read. */
  resident_bytes?: number | null;
  /** The peak of it, in bytes. Absent: not read. */
  resident_peak_bytes?: number | null;
  /** What the figures cover. */
  scope: SampleScope;
  /** The system counter each figure that is present was read from, by the figure's name. */
  source: {
    [name: string]: string;
  };
};

/** Why the ingest refused one row: for good (D-F18-14, D-F18-22). */
export type RowRefusal = "ROW_SCHEMA" | "FIELD_REFUSED" | "ENGINE_UNKNOWN" | "ARTIFACT_UNKNOWN" | "CONDITIONS_NOT_HELD" | "DUPLICATE";

/** Who measured a row. */
export type RowSource = "ours" | "user-shared" | "public";

/** The volume a row's model was read from. */
export type RowStorage = {
  /** The bus, in the knowledge base's words. */
  bus: RowStorageBus;
  /**
   * The probe's measured sequential read, in megabytes per second. Absent or null: not
   * measured.
   */
  seq_read_mbps?: number | null;
};

/**
 * A volume's bus, as the knowledge base names it (`machine-profile.schema.json`,
 * `storage_bus`).
 */
export type RowStorageBus = "nvme" | "sata" | "usb" | "network" | "emmc" | "unknown";

/** The document of `GET /fire/v1/runs/{run_id}/bench`, as the OpenAPI document describes it. */
export type RunBench = {
  /** Every record the benchmark wrote in this run, in the order written. */
  records: BenchRecord[];
};

/** One event of a run. */
export type RunEvent = {
  /** When that line was written; for `progress`, when the bytes were counted. */
  at: Timestamp;
  /** The run. */
  run_id: RunId;
  /**
   * The journal line this is the reading of. It rises through a run, with gaps: not every
   * line of a journal is an event. A `progress` event reads no line: it carries the `seq`
   * of the last line the run had written, which is its action's `step` line, so it sorts
   * after the line that started its action (spec F09, D-F09-112).
   */
  seq: number;
} & ({
  /** The state it left. */
  from: RunState;
  /** The state it is in now. */
  state: RunState;
  type: "state_entered";
} | {
  /**
   * The id of the knowledge base's prepared question. Absent when the question is not a
   * prepared one.
   */
  question?: string | null;
  /** The slot the question is about. */
  slot: string;
  type: "question_asked";
} | {
  /** Who chose it. */
  by: ChosenBy;
  /** The candidate's id. */
  candidate: string;
  /** The slot. */
  slot: string;
  type: "candidate_chosen";
} | {
  /** The candidate that was refused. */
  candidate: string;
  /** Why, as the code of the check that refused it. */
  code: string;
  /** The slot. */
  slot: string;
  type: "choice_refused";
} | {
  /** Why, as a code. */
  cause: string;
  /** The slot. */
  slot: string;
  type: "slot_undecided";
} | {
  /** Whether every slot has a choice. */
  complete: boolean;
  /** Which plan of the run it reviews, counted from 1. */
  plan_revision: number;
  type: "review_ready";
} | {
  /** The kind it is carried out as. */
  kind: StepKind;
  /** The action's position in the plan's list, from 1. */
  n: number;
  /** The recipe the action was resolved from, or the built-in action it is. */
  recipe: KbRef;
  /** The step's id in its recipe. Absent: a built-in action, which is no step of a recipe. */
  step?: string | null;
  type: "step_started";
} | {
  /** Why it was refused or failed, as the action's code. Absent: it did not fail. */
  code?: string | null;
  /** The action's position in the plan's list, from 1. */
  n: number;
  /** How it ended. */
  result: StepResult;
  type: "step_finished";
} | {
  /** The action's position in the plan's list, from 1. */
  n: number;
  /** The instance. Never a definition's slug. */
  service: ServiceId;
  /** The state it is in. */
  state: ServiceState;
  type: "service_state";
} | {
  /**
   * Whether the record was kept and not applied: a verified model file, which a
   * default undo leaves.
   */
  kept: boolean;
  type: "undo_applied";
  /** The undo record's number in the run's undo log. */
  undo_ref: number;
} | {
  /** The action's position in the plan's list, from 1. */
  n: number;
  /** Where the person is asked: a dialog of the system, or the terminal. */
  prompt: ElevationPrompt;
  type: "elevation_requested";
} | {
  /** How many bytes are on disk. */
  done: number;
  /** The action's position in the plan's list, from 1. */
  n: number;
  /** How many bytes the download is. */
  total: number;
  type: "progress";
} | {
  /**
   * Whether the resume hook was set, so the run is carried on by itself after the
   * restart.
   */
  hook: ResumeHook;
  /** The action's position in the plan's list, from 1. */
  n: number;
  /**
   * Who restarts the machine (spec F19, D-F19-16, `AR-F09-F19-2`). Absent on a wait
   * written before Fire said so.
   */
  restart_by?: RestartBy | null;
  type: "waiting_reboot";
  /** What the run waits for: a restart, or a new sign-in. */
  until: RebootUntil;
} | {
  /** The consent flags given with it. */
  consent: ConsentFlag[];
  /** The highest class the person allowed (S2 when the approval states none). */
  max_class: SafetyClass;
  type: "approved";
});

export type RunId = string;

/** What `GET /fire/v1/runs/{run_id}/journal` holds. */
export type RunJournal = {
  /**
   * The newest records, oldest of them first, each exactly as its line holds it. At most
   * [`JOURNAL_TAIL`]; the first one's `seq` says where the tail begins.
   */
  records: JournalRecord[];
  /** How many records the journal holds. */
  total: number;
};

/** Why a run exists; each kind enters the state machine at its own point. */
export type RunKind = "setup" | "resetup" | "change" | "tune" | "update" | "undo" | "uninstall";

/**
 * What `GET /fire/v1/runs` holds: every run of the state root, oldest first, each exactly as
 * its `run.json` holds it.
 */
export type RunList = {
  /** The runs. */
  runs: RunRecord[];
};

/** The policy a run was started with. */
export type RunPolicy = {
  /**
   * The attachment whose policy the run was started under (spec F19, D-F19-4). Absent: the
   * person's settings alone.
   */
  attachment_id?: AttachmentId | null;
  /** The licences the policy accepted for this run (D-F19-13). Absent: none. */
  licences?: LicencePolicy | null;
  /** Reboots. */
  reboot: RebootPolicy;
  /** That attachment's revision when the run started: a later change applies to the next run. */
  revision?: number | null;
  /** Steps of class S3 and S4. */
  risky_steps: RiskySteps;
};

/** `run.json`: one run and where it stands. Rewritten atomically on every state change. */
export type RunRecord = {
  /** The brain that runs this run. Owned by spec F07. */
  brain?: {
    [name: string]: unknown;
  } | null;
  /** Constraints the user set (disk budget, no driver changes, …). Owned by spec F09. */
  constraints: {
    [name: string]: unknown;
  };
  /** When the run was created. */
  created: Timestamp;
  /** When the run reached a final state. */
  finished?: Timestamp | null;
  /** A caller's key: creating a run twice with the same key returns the first run. */
  idempotency_key?: string | null;
  /** The intent of the run, once chosen. */
  intent?: Intent | null;
  /** Why the run exists. */
  kind: RunKind;
  /** The machine the run belongs to. */
  machine_id: MachineId;
  /** How many times the plan was replaced; `0` while there is no plan. */
  plan_revision: number;
  /** The policy in force for this run. */
  policy: RunPolicy;
  /**
   * The SHA-256 of the canonical JSON of the request that created the run, kept beside its
   * `idempotency_key` (spec F12, D-F12-61; spec F01, D-F01-41): a second request with the same
   * key is answered with this run only when its digest is this one. Absent for a run no request
   * with a key created.
   */
  request_sha256?: Sha256Hex | null;
  /** The run's id; also the name of its folder. */
  run_id: RunId;
  /** Schema major of this document. */
  schema_version: number;
  /** The slots the run sets up (text, embeddings, …), as the knowledge base names them. */
  slots: string[];
  /** When work started. */
  started?: Timestamp | null;
  /** The state of the state machine. */
  state: RunState;
  /** The status as the local API shows it. */
  status: RunStatus;
  /** When the record was last written. */
  updated: Timestamp;
};

/**
 * The body of `POST /fire/v1/runs`: the command line's flags of `fire plan` and `fire setup`,
 * and no more (D-F12-63). `slots` joined with the command line's `--slots` (spec F09,
 * D-F09-94; F12, D-F12-58).
 */
export type RunRequest = {
  /** The device the plan is pinned to (D-F12-80). Absent: the knowledge base's best one. */
  device?: DeviceRef | null;
  /** What the person wants from the machine. */
  intent: Intent;
  /** The kind of run: `setup`. */
  kind: RunRequestKind;
  /**
   * The licence classes that are off by default this run switches on, by the release's
   * words, as `fire plan --licence-use` takes them (spec F05, D-F05-43; F12, D-F12-144): for
   * this run and no other, added to an operator's policy. A word that is no such class of the
   * release, or an empty list, is `BODY_INVALID`. Absent: none.
   */
  licence_use?: LicenceClassWord[] | null;
  /** The highest class the run may be granted at. Absent: S2. */
  max_class?: MaxClass | null;
  /**
   * A model the person picked: a model's id, or a hub repository as `owner/name`
   * (`owner/name:<label>` for one build), looked up as `fire plan --model` looks it up — a
   * curated model's repository first, then the release's model candidates (spec F09,
   * D-F09-142). A name in neither is `MODEL_NOT_IN_CATALOG`; a release whose candidates are
   * not on this machine is `kb_not_synced` with the reason `CANDIDATES_NOT_FETCHED`.
   */
  model?: ModelAsked | null;
  /**
   * The models the person picked for the slots other than text, by the slot's word (spec
   * F09, D-F09-146): each a model's id or a curated model's repository, of that slot. The
   * text slot's is `model`, and is not named here too. Absent: none.
   */
  models?: {
    [name: string]: ModelAsked;
  } | null;
  /**
   * The slots to plan, by the knowledge base's words, in order, each once (spec F09,
   * D-F09-94). Absent: `text`, as every run before there could be several. A word that is
   * no slot, an empty list or a slot named twice is `BODY_INVALID`.
   */
  slots?: Slot[] | null;
  /**
   * Whether the review also lists the models nobody here has run that were named on this
   * machine, after every curated one (spec F09, D-F09-142). It chooses none of them: only
   * `model` does. Absent: `false`.
   */
  untested?: boolean;
  /** What the model is for. Absent: the release's default. */
  workload?: WorkloadSlug | null;
};

/** The kind of run a request may create. One, in M5. */
export type RunRequestKind = "setup";

/** The state of the run's state machine. Written to disk before it takes effect. */
export type RunState = "WELCOME" | "KB_SYNC" | "BRAIN_SELECT" | "BRAIN_CHECK" | "PROBE" | "FILTER" | "INTENT" | "PLAN" | "VALIDATE" | "REVIEW" | "EXECUTE" | "BENCH" | "TUNE" | "VERIFY" | "PUBLISH" | "DONE" | "WAITING_APPROVAL" | "WAITING_REBOOT" | "PAUSED_BRAIN" | "ROLLING_BACK" | "FAILED" | "CANCELLED";

/** The run's status as the local API shows it. */
export type RunStatus = "not_started" | "in_progress" | "waiting_approval" | "waiting_reboot" | "paused" | "succeeded" | "failed" | "cancelled";

/** What an undo did to one run. */
export type RunUndone = {
  /** The records an earlier undo had applied. */
  already_undone: number[];
  /** Where the undo stopped, when a record could not be applied. */
  failed?: UndoStopped | null;
  /**
   * The records that can never be applied: every one, whether the plan said so before
   * approval or not.
   */
  irreversible: number[];
  /** What was kept on purpose, with the files that hold it. */
  kept: UndoKept[];
  /**
   * Of those, the ones the approved plan did **not** show as irreversible: what the undo left
   * on the machine without the person having agreed to keep it (spec F15, D-F15-40).
   */
  left: UndoLeft[];
  /** The run. */
  run_id: RunId;
  /** The undo records this undo applied, last effect first. */
  undone: number[];
  /**
   * The instances this run had registered that no undo record named, and that were
   * unregistered first.
   */
  unregistered: ServiceId[];
};

/** How far down the fallback ladder a slot is (D-F09-12). */
export type Rung = "ask" | "ask_again" | "default" | "user";

/** The release running now. */
export type RunningRelease = {
  /** Its sequence, from the install manifest; absent without one. */
  sequence?: number | null;
  /** How its documents were trusted, from the install manifest. */
  trust?: ReleaseTrust | null;
  /** Its version, as `fire --version` prints it. */
  version: string;
};

/**
 * Whether a library the system provides is there (spec F02, D-F02-56). A fact: `missing` is
 * what installing it changes. A runtime that could not be looked for is `null`, not this.
 */
export type RuntimeStatus = "present" | "missing";

/** How risky a step is. A later class is riskier; the classes are ordered. */
export type SafetyClass = "S0" | "S1" | "S2" | "S3" | "S4";

/** One tick of the sampler (D-F18-2): one line of `telemetry/samples/<yyyy-mm-dd>.jsonl`. */
export type Sample = {
  /** When the tick was taken. */
  at: Timestamp;
  /** The processor. Absent: nothing of it was read. */
  cpu?: CpuReading | null;
  /** Each graphics processor that gave a figure, by F02's stable id. Empty: none did. */
  devices?: DeviceReading[];
  /** The sampler's period when it was taken, in milliseconds. */
  interval_ms: number;
  /** Main memory. Absent: nothing of it was read. */
  memory?: MemoryReading | null;
  /**
   * `true`: the device figures were replayed from recorded readings, not read from a card
   * (`fire serve --telemetry-replay`, D-F18-23). Absent: they were read.
   */
  replayed?: boolean;
  /** Each running instance, with its process's figures. Empty: none runs. */
  services?: ServiceReading[];
  /** The volume the model store is on (D-F18-23). Absent: not read. */
  storage?: StorageReading | null;
};

/** What a [`ProcessSample`] covers. Stated because the systems differ in which they can report. */
export type SampleScope = "process" | "tree" | "container" | "external";

/** What keeps a process in. */
export type Sandbox = "landlock" | "profile" | "firewall" | "low_integrity" | "none";

/** A literal a term compares against. */
export type Scalar = string | number | boolean;

/** A literal or a computed value. */
export type ScalarOrComputed = Computed | Scalar;

/** What a [`ScaleRatio`] compares. */
export type ScaleOf = "active_params" | "pixels" | "steps" | "frames";

/** One ratio a slot's figure was scaled by: the plan's figure over the row's reference. */
export type ScaleRatio = {
  /** What is compared. */
  of: ScaleOf;
  /**
   * The plan's figure: the model's active parameters in billions, or its pixels, steps or
   * frames.
   */
  plan: number;
  /** The row's reference figure of the same. */
  reference: number;
};

/** Where the scan specification the probe used came from. */
export type ScanSpecSource = "kb" | "fallback" | "caller";

/**
 * Why an exchange with the ingest did not happen or did not end (D-F18-22): exit 27,
 * `sharing_unavailable`. The rows stay queued.
 */
export type SendFailure = "OFFLINE" | "TIMEOUT" | "HTTP_STATUS" | "CONNECTION_NOT_SECURED" | "INGEST_RATE_LIMITED" | "INGEST_UNAVAILABLE" | "INGEST_NOT_OPEN";

/** `GET /fire/v1/telemetry/series` (D-F18-7). */
export type SeriesDocument = {
  /** The device or the model the series is of. Absent: the metric is the machine's. */
  key?: string | null;
  /** The metric. */
  metric: SeriesMetric;
  /** `[moment, value]`, oldest first; a moment with no figure is left out, never set to 0. */
  points: ([Timestamp, number])[];
  /** What the points were read from. */
  source: SeriesSource;
  /** The step between points, in seconds. */
  step_s: number;
};

/** The figures a series can be of (D-F18-7, D-F18-23). */
export type SeriesMetric = "cpu.busy_percent" | "memory.available_bytes" | "memory.total_bytes" | "device.utilization_percent" | "device.memory_used_bytes" | "device.memory_total_bytes" | "device.temperature_celsius" | "device.power_watts" | "storage.models_free_bytes" | "usage.requests" | "usage.completion_tokens" | "usage.first_byte_ms.p50" | "usage.generation_tps.p50";

/** What a series was read from (D-F18-7). */
export type SeriesSource = "samples" | "minutes" | "minute_buckets";

/**
 * `GET /fire/v1/capabilities`: what this machine serves now, model by model, in the order of
 * `active.json` (`AR-F12-F14-1`; F14 D-F14-10).
 */
export type ServedCapabilities = {
  /** Every slot that is set up. Empty: nothing is. */
  models: ServedCapability[];
};

/** One slot that is set up. */
export type ServedCapability = {
  /** The context it is served at, in tokens. Absent: the configuration states none. */
  context?: number | null;
  /**
   * The plan's estimate of its speed, from the review of the run that published the
   * configuration, as the review holds it. Absent: the review states none.
   */
  estimate?: SpeedEstimate | null;
  /**
   * Its newest benchmark record, as `bench/results.jsonl` holds it. Absent: it was never
   * measured.
   */
  measured?: Measured | null;
  /** The model, by the knowledge base's id. */
  model: KbRef;
  /** The reason word when it does not. */
  reason?: string | null;
  /** Whether it stays loaded or is loaded on demand. */
  residency: ResidencyMode;
  /** The engine instance that serves it. */
  service_id: ServiceId;
  /** Whether it serves now. */
  serving: boolean;
  /** The slot. */
  slot: string;
};

/** One model that is set up, and whether the endpoint serves it now. */
export type ServedModel = {
  /** The model, by the name a client sends. */
  model: string;
  /**
   * Why it is not serving, in one fixed word: the endpoint's own reason for a request
   * that names it (`STARTING`, `RESTARTING`, `NOT_RUNNING`, `DEGRADED`), or what kept it
   * from being started (`NOT_REGISTERED`, `ON_DEMAND`, or the code of the start that
   * failed). Absent when it is serving.
   */
  reason?: string | null;
  /**
   * Whether the instance is started with the server and kept loaded. `false` is stated:
   * it is loaded on demand.
   */
  resident: boolean;
  /** The instance the configuration names for it. */
  service_id: ServiceId;
  /** Whether its engine is ready now. `false` is stated, and `reason` says why. */
  serving: boolean;
  /** The slot. */
  slot: string;
  /**
   * For a slot set up with a build of a model nobody has run, that a person took: where it is
   * from on the hub, and its licence as the tier states it (spec F12, D-F12-144). Absent for
   * every curated model, and while the release in use cannot be read.
   */
  untested?: Untested | null;
};

export type ServerId = string;

/** Fire's own timing of one request, from the endpoint (spec F11, D-F11-23). */
export type ServerShare = {
  /** How many requests the instance was serving when this one arrived. `0` is a count. */
  in_flight: number;
  /**
   * How long the request waited before it was let through to the engine, in
   * milliseconds. `0` is a measurement: it did not wait.
   */
  queued_ms: number;
  /**
   * From the request's body having been read to the last byte written to the client, in
   * milliseconds.
   */
  total_ms: number;
  /**
   * From sending the request to the engine to the first byte of its answer, in
   * milliseconds. Absent: the request never reached an engine.
   */
  upstream_first_byte_ms?: number | null;
};

export type ServiceId = string;

/**
 * The document of `GET /fire/v1/services/{service_id}/logs` (spec F14, `AR-F12-F14-5`): the
 * newest lines of what the engine instance printed, each as it is in the file — captured,
 * bounded and redacted by the launcher (F10 D-F10-22), never parsed here.
 */
export type ServiceLog = {
  /** The newest lines, oldest first. Empty: the instance printed nothing yet. */
  lines: string[];
  /** Whether older lines are in the file and not here. */
  truncated: boolean;
};

/** One running instance's figures. */
export type ServiceReading = {
  /** Its process's share of one logical processor's time, per cent. Absent: not read. */
  cpu_percent?: number | null;
  /** The instance. */
  id: ServiceId;
  /** The id the model it serves is served under. Absent: not known. */
  model?: string | null;
  /** Its process's resident memory, in bytes. Absent: not read. */
  resident_bytes?: number | null;
  /** Its state. */
  state: ServiceState;
};

/**
 * The references that are a service definition's own, a closed list. Fire fills each in at
 * the moment it starts the process and at no other; none is ever in a plan or a journal.
 *
 * They are written like a parameter's reference, and [`ServiceRef::of`] is the one function
 * that tells them from one. Every other reference in a definition is a parameter of the
 * recipe that registers it.
 */
export type ServiceRef = "{port}" | "{upstream_key}" | "{upstream_key_file}" | "{state_dir}";

/** For an external service: what controlling it touches. */
export type ServiceScope = "user" | "system";

/** The states of an instance. The list is closed, and so are the moves (spec F10, D-F10-18). */
export type ServiceState = "registered" | "starting" | "ready" | "stopping" | "stopped" | "exited" | "degraded";

/** An instance now. Built when asked; never written to a file. */
export type ServiceStatus = {
  /**
   * The account its running process runs as, when that is not Fire's own: the engines'
   * account at system scope (spec F19, D-F19-71). Absent: it runs as Fire's own account, or
   * no process is running.
   */
  account?: string | null;
  /**
   * How its running process is confined, as the launcher applied it (spec F10, D-F10-70).
   * Absent: no process is running.
   */
  confinement?: Confinement | null;
  /** The definition it is an instance of. */
  definition: KbRef;
  /** The engine or runtime. */
  engine: KbRef;
  /**
   * For an instance of an install Fire did not make: where it answers, its scope and the
   * install, so that every reader shows it as not installed by Fire, which never starts,
   * stops or updates it (spec F10, D-F10-130). Absent: Fire starts the instance itself.
   */
  external?: ExternalInstall | null;
  /** How its last process ended. Absent: none has ended yet. */
  last_exit?: ExitReport | null;
  /**
   * The measurement of its last successful start. Absent: it has not been started
   * successfully by this supervisor.
   */
  load?: LoadReport | null;
  /** Where its captured output is, relative to the state root, with forward slashes. */
  log: string;
  /** The model it serves. */
  model: KbRef;
  /**
   * The acts the server would accept for it now (D-F01-52): `start`, `stop`, `restart`, in
   * that order. Empty: none, or the document was not made by a server that offers acts.
   */
  offers?: Act[];
  /** The process id. Absent: no process is running. */
  pid?: number | null;
  /**
   * The loopback port the process listens on, for the person who runs the machine. Absent:
   * no process is running. It is never the contract of the model endpoint.
   */
  port?: number | null;
  /**
   * How many times it was started again after ending by itself, inside the last ten
   * minutes.
   */
  restarts: number;
  /** The instance. */
  service_id: ServiceId;
  /** Since when it has been in that state. */
  since: Timestamp;
  /** The slot it serves. */
  slot: string;
  /** Its state. */
  state: ServiceState;
  /**
   * How the per-start secret is presented. `none` says the engine's port is open to every
   * program on the machine.
   */
  upstream_auth: UpstreamAuth;
};

/** The document of `GET /fire/v1/services`. */
export type Services = {
  /** Every instance, sorted by id. Empty: this server owns none. */
  services: ServiceStatus[];
};

/**
 * What a model of a slot other than `text` is planned and benchmarked at (D-K07-16).
 *
 * Every member is optional here; which ones a slot needs is the knowledge base's validator's
 * rule, and the planner says which one is missing instead of planning without it.
 */
export type Serving = {
  /** For `video`: the frames of one clip. */
  frames?: number | null;
  /** For `image` and `video`: the height, in pixels. */
  height?: number | null;
  /**
   * For `embeddings` and `rerank`: the longest input, in tokens — the plan's fixed context
   * (spec F06, D-F06-65). At most the native context.
   */
  max_input_tokens?: number | null;
  /** For `image` and `video`: `width` × `height`, stated for the arithmetic. */
  pixels?: number | null;
  /**
   * Members of the route's request the model needs and a client may not know, sent as they
   * are by a benchmark and a verification after the profile's own (D-K07-28). Empty: none.
   */
  request?: {
    [name: string]: unknown;
  };
  /** The other sizes the model is published for, as `<w>x<h>`. Empty: none stated. */
  sizes?: string[];
  /** For `image` and `video`: the sampling steps planned and benchmarked. */
  steps?: number | null;
  /** For `image` and `video`: the width planned and benchmarked by default, in pixels. */
  width?: number | null;
  /**
   * What the model holds beyond its weights and its engine's buffers, term by term (spec
   * F06, D-F06-67). Empty: it states none.
   */
  working_set?: WorkingSetTerm[];
  [name: string]: unknown;
};

/** What a session is handed over as: the body of `POST /fire/v1/sessions`. */
export type Session = {
  /** How long it lasts, in seconds, unless the server stops first. */
  expires_in_s: number;
  /** The token a page sends in `Authorization: Bearer` from now on. */
  session_token: string;
};

/**
 * `GET /fire/v1/settings`: what a person may set on the dashboard, each with whether it may be
 * changed here (`AR-F12-F14-8`; F14 D-F14-17, D-F14-18). The listening port is not one of them.
 */
export type Settings = {
  /**
   * Web pages allowed to call the endpoint (`AR-F11-F14-2`). Not writable until the endpoint
   * answers them (F11's CORS).
   */
  cors_origins: OriginsSetting;
  /** Programs on this machine may call the endpoint without a key (`AR-F11-F14-1`). */
  keyless_loopback: FlagSetting;
  /**
   * Where model files are kept, when not under the state root. Not writable: the store keeps
   * its files under the state root until F05 builds one outside it (Q-F05-8).
   */
  models_dir: FolderSetting;
  /** How Fire itself is updated (F17). */
  updates_mode: UpdateModeSetting;
};

/** The body of `POST /fire/v1/settings`: the settings to change, each optional, at least one. */
export type SettingsChange = {
  /** Programs on this machine without a key. */
  keyless_loopback?: boolean | null;
  /** How Fire itself is updated. */
  updates_mode?: UpdateMode | null;
};

/**
 * What the page may do now, as the `Host` says (D-F12-65): the page draws exactly the buttons
 * the server would accept and decides none of them.
 */
export type SetupState = {
  /** The process that holds the lock, when `writer` is `other`. */
  holder_pid?: number | null;
  /**
   * The commands the `Host` would accept now, in the fixed order of [`Offer`]. `plan` is a new
   * run, offered whenever one would be accepted.
   */
  offers: Offer[];
  /**
   * Present when the hardware changed since the run that published `active.json` was
   * planned (D-F12-66).
   */
  rerun?: Rerun | null;
  /**
   * The setup run the page is about: the one being carried; else the newest setup run, the one
   * the person acted on last (D-F12-93). Absent when the root holds none.
   */
  run_id?: RunId | null;
  /** What that run waits for. Absent when it waits for nothing. */
  waiting?: Waiting | null;
  /**
   * Who holds the single-writer lock: this server, or another process. Absent when nobody
   * does.
   */
  writer?: Writer | null;
};

export type Sha256Hex = string;

/** One row the ingest accepted. */
export type ShareAccepted = {
  /** Its place in the envelope, from 0. */
  index: number;
  /** The id the ingest gave it. */
  row_id: string;
};

/** The ingest's `200` answer (D-F18-13). */
export type ShareAnswer = {
  /** The rows it kept. */
  accepted: ShareAccepted[];
  /** The rows it refused. */
  rejected: ShareRejected[];
};

/** The knowledge-base release a set of rows was measured under (D-F18-13). */
export type ShareKb = {
  /** The release's channel. */
  channel: Channel;
  /** The release number. */
  release: number;
};

/** `GET /fire/v1/sharing/preview` and `fire share preview` (D-F18-14). */
export type SharePreview = {
  /** The envelopes the next send would post, in the order it would post them. */
  envelopes: PreviewEnvelope[];
  /** The records that will not be sent, newest first. */
  not_shared: NotSharedRecord[];
};

/** One row the ingest refused. */
export type ShareRejected = {
  /** Why. */
  code: RowRefusal;
  /** Its place in the envelope, from 0. */
  index: number;
};

/** One shared runtime, as the probe found it. */
export type SharedRuntime = {
  /** Whether it is there. */
  status: RuntimeStatus;
  /**
   * Its version, as the runtime states it (`14.50.35719.0`, `1.3.280`). `null`: not stated,
   * or not there.
   */
  version: string | null;
};

/**
 * The shared runtimes an engine build loads and the system provides (spec F02, D-F02-56). A
 * field that is `null` has an entry in `unknown[]` saying why.
 */
export type SharedRuntimes = {
  /**
   * AMD's HIP runtime library, with the install's own version where it writes one (spec F02,
   * D-F02-76; `KR-FPROBE-4`). Linux; left out of the document when not read.
   */
  rocm?: SharedRuntime | null;
  /** The Visual C++ runtime in the system folder, on Windows. */
  vc_runtime: SharedRuntime | null;
  /** The Vulkan loader, on Windows and Linux. */
  vulkan_loader: SharedRuntime | null;
};

/** What a person may do with the switch now (`AR-F12-F14-12`). */
export type SharingOffer = "on" | "off" | "send";

/** `GET /fire/v1/sharing` and `fire share status` (D-F18-16). */
export type SharingStatus = {
  /** Who decided it last. Absent: nobody yet. */
  decided_by?: DecidedBy | null;
  /** Where rows are sent. Absent: this build knows no ingest that is open yet (D-F18-21). */
  endpoint?: string | null;
  /** The last exchange. Absent: none yet. */
  last_exchange?: LastExchange | null;
  /** Why the last attempt failed. Absent: it did not. */
  last_failure?: SendFailure | null;
  /**
   * The attachment to a controller states the switch (spec F19, D-F19-19): it is the
   * controller's, and a person's `on` or `off` is refused with `SETTING_MANAGED`. Absent: the
   * person's.
   */
  managed?: boolean;
  /** The earliest the server's sender tries again. Absent: no attempt is due. */
  next_attempt?: Timestamp | null;
  /** What a person may do now. */
  offers: SharingOffer[];
  /** When it was last turned on. Absent: it was left at its default. */
  on_since?: Timestamp | null;
  /** Records the next send would post. */
  queued: number;
  /** Whether anonymous hardware and benchmark results are shared. */
  results: boolean;
  /**
   * When the switch was shown to a person or decided by a flag or a controller. Absent:
   * never — and then nothing is sent, whatever `results` says.
   */
  shown_at?: Timestamp | null;
  /** What is shared, in one sentence. */
  what: string;
};

/** The body of `POST /fire/v1/sharing`: on or off (spec F18, D-F18-16). */
export type SharingSwitch = {
  /** Whether anonymous benchmark results are shared. */
  results: boolean;
};

/** A shell a ready-made command is written for. */
export type Shell = "posix" | "powershell";

/** What a sign-in asks the person to do while it waits (F08's device grant). Never a token. */
export type SignInProgress = {
  /** For how many more seconds the code is good. */
  expires_in_s: number;
  /** What the person types. */
  user_code: string;
  /** Where they type it. */
  verification_uri: string;
};

/** What `POST /fire/v1/auth/sign-out` answers: what `fire auth logout --json` prints. */
export type SignedOut = {
  /**
   * Why the session could not be revoked at the issuer, when it could not; this machine is
   * signed out all the same.
   */
  revocation_failed?: string | null;
  /** Whether this machine is signed out now. */
  signed_out: boolean;
};

/** How large a model is, in the classes the intents policy keys its floors on. */
export type SizeClass = "tiny" | "small" | "medium" | "large" | "moe" | "xl-moe";

/** A modality slot a model or an engine serves. */
export type Slot = "text" | "embeddings" | "rerank" | "stt" | "tts" | "image" | "video" | "realtime";

/**
 * What a slot's figure rests on, for the weights held on one device: the prior row that
 * applied and each ratio it was scaled by (spec F06, D-F06-68).
 */
export type SlotBasis = {
  /** What the prior rests on. */
  basis: PriorBasis;
  /** The coefficient the row states. */
  coefficient: PriorCoefficient;
  /** The device. */
  device: string;
  /** The prior row whose mixture-of-experts factor was applied, for a model that is one. */
  moe_prior?: string | null;
  /** The kind of memory it is. */
  pool: MemoryPool;
  /** The prior row that applied, by its id in the knowledge base's table. */
  prior: string;
  /** How many measured rows that prior was pooled from. Nought for a proposal. */
  prior_rows: number;
  /**
   * Each ratio the coefficient's definition names, in the order applied. Empty: it names
   * none.
   */
  ratios?: ScaleRatio[];
  /** What the prior's range is. Absent when it states none. */
  spread?: SpreadKind | null;
};

/**
 * The estimate of a slot other than `text`, in the slot's own figure and unit (spec F06,
 * D-F06-64, D-F06-66, D-F06-68): a range with its evidence level, as a speed is.
 */
export type SlotEstimate = {
  /** What the figure rests on, per device that holds weights. */
  basis: SlotBasis[];
  /** The figure, in the metric's unit. */
  figure: SpeedRange;
  /**
   * Beside `tts_rtf`: the milliseconds to the first audio of an answer. Absent: no prior
   * states it, or the slot is not `tts`.
   */
  first_audio_ms?: SpeedRange | null;
  /** How much the figure can be trusted. */
  level: EvidenceLevel;
  /**
   * The test kind whose figure this is: `emb_tps`, `asr_rtf`, `tts_rtf`, `img_s`, `vid_s`.
   * [`TestKind::higher_is_better`] says which way is better.
   */
  metric: TestKind;
};

/** Whether a slot of a plan of several stays loaded (spec F09, D-F09-95). */
export type SlotResidency = "resident" | "on_demand";

/** One slot of the review. */
export type SlotReview = {
  /** The reason a brain abstained with, when one did. */
  abstained?: ReasonText | null;
  /** The chosen candidate, when the slot has one. */
  chosen?: Ranked | null;
  /** Who chose it. */
  chosen_by?: ChosenBy | null;
  /** The candidates the ranking kept out, each with every reason. */
  kept_out: KeptOut[];
  /** The other candidates that passed every filter, in rank order. Any of them can be picked. */
  others: Ranked[];
  /** What stood in the way of the ranking as a whole. */
  problems: Reason[];
  /** The choices the hard-constraint check refused on the way. */
  refused: RefusedChoice[];
  /**
   * Whether the slot stays loaded or is loaded on demand, in a plan of several slots (spec
   * F09, D-F09-101). Absent in a plan of one slot, which is resident as every plan before
   * M6.
   */
  residency?: SlotResidency | null;
  /** On which rung of the ladder. */
  rung?: Rung | null;
  /** The slot. */
  slot: string;
  /** The task quality was judged for, when it was (spec F06, D-F06-44). */
  task?: string | null;
  /** The two candidates two samples named, when they differed. */
  tied?: [string | null, string | null] | null;
  /** The questions that were asked and that nobody answered. */
  unanswered: Card[];
  /** Why the slot has no choice, when it has none. */
  undecided?: Undecided | null;
  /** The reason, in one sentence. */
  why?: string | null;
  /** What the model is for: the workload the slot was ranked for (spec F09, D-F09-81). */
  workload?: string | null;
};

/** The Smart App Control setting (spec F02, D-F02-79). */
export type SmartAppControl = "off" | "evaluation" | "on";

/** Where a fact came from. */
export type Source = "api" | "sysfs" | "procfs" | "registry" | "firmware" | "cli" | "measured" | "derived" | "kb_table" | "guess";

/** Where a fact in an article came from, and when it was read. */
export type SourceRef = {
  /** The date the fact was checked. */
  read: KbDate;
  /** The source's address. */
  url: string;
};

/** What a speed estimate rests on, for the weights held on one device. */
export type SpeedBasis = {
  /** The value of that fact on this machine, in gigabytes per second. */
  bandwidth_gbps?: number | null;
  /**
   * What the prior rests on: figures derived from published rows, or a proposal with no
   * measurement behind it. A plan must be able to say which.
   */
  basis: PriorBasis;
  /** The bytes one token reads from this device. */
  bytes_per_token: number;
  /** The device. */
  device: string;
  /** The prior row whose mixture-of-experts factor was applied, for a model that is one. */
  moe_prior?: string | null;
  /** For a prior that is a fraction: the fact it is a fraction of. */
  of?: string | null;
  /**
   * The fixed cost per token laid on this figure (spec F06, D-F06-92). Absent: no row of it
   * applied, the row could not be used, or the model is not held whole on this device.
   */
  overhead?: TokenOverhead | null;
  /** The kind of memory it is. */
  pool: MemoryPool;
  /**
   * The first `pp_reference_tps` row that applies to this device, found as the bandwidth row
   * is: what a measured prompt speed is scaled by and named against when a benchmark states
   * the row's coefficients (spec F18, D-F18-45). Absent: none applies.
   */
  pp_prior?: string | null;
  /** That row's `reference_params_b`. Absent with it. */
  pp_reference_params_b?: number | null;
  /** The prior row that applied, by its id in the knowledge base's table. */
  prior: string;
  /** How many measured rows that prior was pooled from. Nought for a proposal. */
  prior_rows: number;
  /**
   * What the rows this figure rests on rest on, named without an address (spec F06,
   * D-F06-93): one entry for each kind of data each row names in its neutral references —
   * the bandwidth row, the mixture-of-experts row and the fixed-cost row — with that row's
   * count of rows. Empty: none of them names one.
   */
  rests_on?: PriorSource[];
  /**
   * What the prior's range is: percentiles, or the smallest and largest of a few rows.
   * Absent when the prior states no range, and then the estimate's two ends rest on one
   * figure.
   */
  spread?: SpreadKind | null;
};

/**
 * What generation speed was measured, against what the prior gave, for one engine on one set
 * of devices.
 */
export type SpeedCalibration = {
  /** The backend. Absent: the candidate stated none. */
  backend?: Backend | null;
  /** The devices that held the weights, in the plan's order. */
  devices: string[];
  /** The engine. */
  engine: KbRef;
  /**
   * The test kind the ratio is of (spec F06, D-F06-72). Absent: `tg`, as every entry
   * written before there could be another. The ratio is always of a speed in the better
   * direction: measured over estimated where more is better, estimated over measured where
   * less is.
   */
  metric?: TestKind | null;
  /** Every observation the ratio rests on, oldest first. At least one. */
  observations: SpeedObservation[];
  /**
   * What an estimate on these devices is multiplied by: the middle value of the
   * observations' ratios of measured to prior.
   */
  ratio: number;
};

/** How fast a candidate is expected to generate, as a range with its evidence level. */
export type SpeedEstimate = {
  /** What the figure rests on, per device that holds weights. */
  basis: SpeedBasis[];
  /** The context depth the figure is for, in tokens. */
  depth: number;
  /**
   * How much the numbers can be trusted. `prior` until something has been measured on this
   * machine.
   */
  level: EvidenceLevel;
  /** Generation speed in tokens per second. */
  tg_tps: SpeedRange;
};

/** One benchmark's generation speed against the prior's. */
export type SpeedObservation = {
  /** Measured, in tokens per second: the engine's count over the time Fire measured. */
  measured_tps: number;
  /**
   * What the prior gave for the same model at the time, before any calibration, in tokens
   * per second: the middle of its range.
   */
  prior_tps: number;
  /** The record of `bench/results.jsonl` it was measured in. */
  record_id: string;
};

/** A speed as a range. Always all three: there is no way to carry the middle without the ends. */
export type SpeedRange = {
  /** The high end. */
  high: number;
  /** The low end. */
  low: number;
  /** The middle: the prediction, where one number is wanted for a comparison. */
  mid: number;
};

/** What a prior's `low` and `high` are. */
export type SpreadKind = "p10-p90" | "range";

/** Why a start fails. The list is closed and each code has one sentence (spec F10, D-F10-17). */
export type StartError = "LIFECYCLE_NOT_BUILT" | "HARDENING_REFUSED" | "ENV_RESERVED" | "PORT_NOT_TAKEN" | "MANIFEST_MISMATCH" | "MEMORY_NOT_AVAILABLE" | "SPAWN_REFUSED" | "PORT_UNAVAILABLE" | "EXITED_BEFORE_READY" | "READY_TIMEOUT" | "PROOF_FAILED" | "NOT_LOOPBACK" | "DEVICE_NOT_FOUND" | "EXTERNAL_NOT_RUNNING" | "EXTERNAL_NOT_FIRES" | "EXTERNAL_NOT_ITS_OWNER" | "CANCELLED";

/** The document of `GET /fire/v1/status`. */
export type Status = {
  /**
   * What is wrong now, each as the spec that knows the condition says it, in the order of
   * F14 D-F14-10's table (`AR-F12-F14-2`). Absent: nothing is wrong, or the server is older
   * than M7.
   */
  alerts?: Alert[];
  /**
   * The names of the resources this server serves, sorted. A client asks for a feature by
   * name instead of guessing from a version; names are only ever added.
   */
  api_features: string[];
  /** The version of the control plane: `v1`. */
  api_version: string;
  /**
   * The attachment to a controller and the policy in force (spec F19, D-F19-8): `attached:
   * false` with the policy when there is none. Absent: a server older than M8.
   */
  attachment?: AttachmentView | null;
  /** The release channel the running Fire was built for. */
  channel: Channel;
  /** The commit the running Fire was built from, or `unknown`. */
  commit: string;
  /**
   * The model endpoint on this server's socket, and what it serves. Absent: this server
   * serves no endpoint.
   */
  endpoint?: EndpointStatus | null;
  /** The layout version this Fire writes. */
  layout_version: number;
  /** The id of this machine, from the install record. */
  machine_id: MachineId;
  /**
   * The long operation in hand, or the last that ended (D-F12-62). Absent while there has
   * been none, and without a `Host`.
   */
  operation?: Operation | null;
  /** `debug` or `release`. */
  profile: string;
  /**
   * Whether this API can change anything. `true`: it has no writing route; `false`: a `Host`
   * is mounted (D-F12-65).
   */
  read_only: boolean;
  /** The schema major this Fire writes. */
  schema_version: number;
  /** The install scope, from the install record. */
  scope: InstallScope;
  /**
   * The id of this start of the server (`AR-F12-F16-2`): made when `fire serve` started and
   * kept in its memory only. A client that opened a session compares it with the id it was
   * given then: another id is another server, on which that session is not open. Absent from
   * a server older than M7; this server always states it.
   */
  server_id?: ServerId | null;
  /** What the page may do now, as the `Host` says (D-F12-65). Absent without a `Host`. */
  setup?: SetupState | null;
  /** What state the machine's setup is in. */
  state: FireState;
  /** The target triple the running Fire was built for. */
  target: string;
  /** The version of the running Fire, as `fire version --json` prints it. */
  version: string;
};

/** The closed vocabulary of what a recipe step may be. What each kind does is spec F04. */
export type StepKind = "fetch" | "unpack" | "link" | "py_env" | "container" | "run" | "write_file" | "os_setting" | "pkg" | "installer" | "service" | "probe" | "http_check" | "benchmark" | "ask" | "wait" | "reboot";

/** The list of a recipe variant a step is in. */
export type StepPhase = "steps" | "verify" | "rollback";

/**
 * Which step of which recipe, or which built-in action of Fire.
 *
 * A line written before M3 holds `recipe`, `variant`, `n` and `kind` and nothing else, and
 * still reads: what it does not state is absent here, never a guess (spec F01, D-F01-24).
 */
export type StepRef = {
  /**
   * The step's id in its recipe: what `on_failure` and the knowledge base's run log are keyed
   * by. Absent on a line written before M3, and for a built-in action, which is no step of a
   * recipe. Absent means "not recorded"; it is never an empty string.
   */
  id?: string | null;
  /** What kind of step it is. A built-in action states the kind it is carried out as. */
  kind: StepKind;
  /**
   * Position of the step in its list, from 1. The list is the one `phase` names. On a line
   * that states no phase it is the position its writer counted, which before M3 was the
   * position in the recipe.
   */
  n: number;
  /**
   * Which list of the variant the step is in. Absent on a line written before M3 and for a
   * built-in action. Absent means "not recorded": a reader must not take it for `steps`.
   */
  phase?: StepPhase | null;
  /**
   * The recipe, as the knowledge base names it (`<subject>/<verb>`), or one of Fire's own
   * built-in actions, named `<area>/<action>` (see [`crate::BuiltinAction`]). The two cannot be
   * confused: a recipe id begins with an article id, and an article id has a dot in it.
   */
  recipe: KbRef;
  /**
   * The recipe variant the step belongs to. Absent for a built-in action, which has no
   * variant. Never an empty string.
   */
  variant?: string | null;
};

/** How a step, or an undo, ended. */
export type StepResult = "ok" | "failed" | "skipped" | "cancelled";

/** How a volume is attached. */
export type StorageBus = "nvme" | "sata" | "usb" | "sd" | "virtual" | "network" | "unknown";

/** What a volume is made of. */
export type StorageMedia = "ssd" | "hdd" | "unknown";

/** The model store's volume. */
export type StorageReading = {
  /** Its free space, in bytes. Absent: not read. */
  models_free_bytes?: number | null;
};

/** What Fire keeps on a volume. */
export type StorageRole = "system" | "state_root" | "model_store" | "temp";

/** One volume. */
export type StorageVolume = {
  /** How it is attached. */
  bus: StorageBus;
  /** The file system. */
  filesystem: string | null;
  /** Free space right now. */
  free_bytes: number | null;
  /** What Fire keeps on it. */
  holds: StorageRole[];
  /** The stable device id, `storage:<mount>`. */
  id: DeviceId;
  /** What it is made of. */
  media: StorageMedia;
  /** The mount point, in the form the operating system reports it. */
  mount: string;
  /** Measured 4 KiB random read rate; absent in a fast probe. */
  rand_read_4k_iops: number | null;
  /** Measured 64 KiB random read speed; absent in a fast probe. */
  rand_read_64k_mbps: number | null;
  /** Whether it refuses writes. */
  read_only: boolean | null;
  /** Whether it can be unplugged. */
  removable: boolean | null;
  /** Measured sequential read speed; absent in a fast probe. */
  seq_read_mbps: number | null;
  /** Where each field of this block came from. */
  sources?: {
    [name: string]: FactSource;
  };
  /** Its size. */
  total_bytes: number | null;
};

/**
 * `GET /fire/v1/models`: what the store keeps (`AR-F12-F14-6`; F14 D-F14-11), file by file in
 * the order of their names, with the slots that serve each and the runs that keep it.
 */
export type StoreInventory = {
  /** Every file the store keeps. Empty: none. */
  files: StoredFile[];
  /** Their sizes together, in bytes. */
  total_bytes: number;
};

/**
 * The shape of a model store, as the probe knows how to read it.
 *
 * Closed, because each value is a reader. A new *location* is knowledge-base data and needs no
 * change here; a new *shape* is code and does.
 */
export type StoreLayout = "flat_files" | "publisher_tree" | "content_addressed" | "hub_cache";

/** One file the store keeps. */
export type StoredFile = {
  /** The artifacts it is, by the id of their pin. */
  artifacts: KbRef[];
  /** Its size, in bytes. */
  bytes: number;
  /** The runs whose undo would remove it, oldest first. Empty: none. */
  kept_by: RunId[];
  /** The slots of `active.json` whose artifact it is. Empty: none serves it. */
  served_by: string[];
  /** Its SHA-256, which is its name. */
  sha256: string;
  /** Where its bytes came from. */
  source: ArtifactSource;
};

/** Something the rules could not settle. */
export type SummaryWarning = {
  /** A stable code. */
  code: string;
  /** What was missing, in a sentence. */
  detail: string;
};

/** One line of `telemetry/events/<yyyy-mm-dd>.jsonl`, and of the cursor feed (D-F18-5). */
export type TelemetryEvent = {
  /** When it happened. Absent only on a `gap` line. */
  at?: Timestamp | null;
  /** Its figures: a small object per kind (D-F18-5). */
  data: {
    [name: string]: unknown;
  };
  /** What it is about. */
  kind: TelemetryEventKind;
  /** Rises by one per event across day files, from 1. `null` only on a `gap` line. */
  seq: number | null;
};

/** What a [`TelemetryEvent`] is about (D-F18-5). */
export type TelemetryEventKind = "minute" | "run" | "benchmark" | "service" | "update" | "kb" | "sharing" | "attachment" | "gap";

/** What a test of a benchmark measures. */
export type TestKind = "pp" | "tg" | "ttft" | "load" | "asr_rtf" | "tts_rtf" | "tts_ttfa_ms" | "img_s" | "vid_s" | "emb_tps" | "tg_streams";

/** One test of a profile, as it was run. */
export type TestRecord = {
  /** Why the test has no figure. Absent when it has one. */
  absent?: Absent | null;
  /**
   * The length the profile asks for, in tokens: of the prompt for a test of the prompt,
   * of the answer for a test of generation. Absent: the profile states none.
   */
  asked_tokens?: number | null;
  /**
   * The length of the recording the test sent, in milliseconds, as the release's pin of it
   * states (spec F06, D-F06-85). Absent: the test sends no recording, or the pin states no
   * length.
   */
  clip_ms?: number | null;
  /** One entry per measured repetition, in order. Empty: the test sends no request. */
  samples?: RequestSample[];
  /**
   * Whether how much of the prompt file was sent was chosen with the release's own
   * estimator of tokens. `true`: the length sent is an estimate, and what the engine
   * counted is in the samples. `false`: nothing was estimated.
   */
  sent_is_estimate: boolean;
  /** The test. */
  test: TestKind;
};

/** How warm the machine says it is. */
export type ThermalState = "nominal" | "fair" | "serious" | "critical";

/** How large a machine is, inside its family. */
export type Tier = "xs" | "s" | "m" | "l" | "xl" | "xxl";

/** Where the tier of a release stands on this machine, for `fire kb status` and the local API. */
export type TierStatus = {
  /** How many builds they name. */
  builds?: number | null;
  /** What fetching the tier's single-file lines costs, in bytes: every such archive together. */
  bytes?: number | null;
  /** How many candidates the tier holds. */
  count?: number | null;
  /**
   * What fetching its folder lines costs, in bytes, when the release has any (spec F03,
   * D-F03-62): they are fetched only when asked, `fire kb sync --candidates folders`.
   */
  folder_bytes?: number | null;
  /** Whether every archive of its folder lines is on this machine, when it has any. */
  folders_on_disk?: boolean | null;
  /** Whether every archive of its single-file lines is on this machine. */
  on_disk: boolean;
  /** Why the tier cannot be used, when it cannot: its code. */
  problem?: string | null;
  /** The day the tier was read from the hub. */
  read?: string | null;
  /**
   * How many of those are of an archive the release in use does not name: they give
   * nothing until they are named again.
   */
  stale: number;
  /** How many candidates a person named on this machine. */
  taken: number;
};

/** UTC, RFC 3339, millisecond precision, `Z` suffix. */
export type Timestamp = string;

/**
 * The fixed cost per token as it was laid on a figure (spec F06, D-F06-92): which row gave it
 * and what it was.
 */
export type TokenOverhead = {
  /**
   * Whether the cap decided it: `max_share` of the reference file's own token time on this
   * device was smaller than the row's value.
   */
  capped: boolean;
  /**
   * The fixed cost laid on the middle figure, in milliseconds: the row's value, or the cap
   * where that is smaller.
   */
  ms: number;
  /** The `token_overhead_ms` row, by its id. */
  prior: string;
  /** The bytes one token reads at which the correction is nought, in gigabytes. */
  reference_gb: number;
};

/** A move of the state machine. */
export type Transition = {
  /** The state left. */
  from: RunState;
  /** The state entered. */
  to: RunState;
};

/** What became of a configuration. */
export type TrialOutcome = "kept" | "rejected" | "failed" | "cut";

/** How a release's signatures were trusted (spec F03, D-F03-13). */
export type TrustLevel = "built_in" | "development";

/** What a tuning did. */
export type Tuning = {
  /** The configuration the engine was started with before the tuning: the plan's. */
  base: {
    [name: string]: unknown;
  };
  /**
   * What the base measured before the tuning, in `unit`: the figure a configuration must
   * beat to be kept. Absent: it was not measured, or its measurement did not count.
   */
  base_value?: number | null;
  /**
   * The time the tuning was given, in seconds. Absent: none was stated — not by the
   * tuning article and not by the policy — and then nothing is tuned.
   */
  budget_seconds?: number | null;
  /** The engine that was tuned. */
  engine: KbRef;
  /**
   * The configuration kept, by its position in `rows`. Absent: none was kept, and the
   * engine stays as the plan started it.
   */
  kept?: number | null;
  /**
   * What each configuration is judged by, by the result row's name of the test (`tg`:
   * generation, in tokens per second). Higher is better.
   */
  metric: string;
  /** Every configuration tried, in the order it was tried. */
  rows: TuningRow[];
  /** The run. */
  run_id: RunId;
  /** Schema major of this document. */
  schema_version: number;
  /** Where the tuning stands, or how it ended. */
  status: TuningStatus;
  /** The metric's unit. */
  unit: string;
  /** When the document was last replaced. */
  updated: Timestamp;
  /** Why that one was kept, or why none was. */
  why: string;
};

/** One configuration that was tried. */
export type TuningRow = {
  /** Why it failed or was cut, as the code the caller gave. Absent otherwise. */
  code?: string | null;
  /** How long the trial took, in milliseconds on the tuning's clock. */
  elapsed_ms: number;
  /** The value of every knob. */
  knobs: {
    [name: string]: unknown;
  };
  /** What the machine was doing while it was measured. Absent: nothing was measured. */
  load?: LoadSample | null;
  /** What became of it. */
  outcome: TrialOutcome;
  /** Its position, from nought, in the order tried. */
  position: number;
  /** The benchmark record it was measured in. Absent: none was made. */
  record_id?: string | null;
  /**
   * Whether the benchmark profile's requirement of the machine held. Absent: nothing was
   * measured, or it could not be judged. A value measured when it did not hold is kept here
   * and can never be the one kept.
   */
  require_held?: boolean | null;
  /**
   * The measured value, in `unit`. Absent: the configuration did not load, did not verify,
   * was cut by the time box before anything was measured, or the engine counted nothing —
   * never nought.
   */
  value?: number | null;
};

/** Where a tuning stands. */
export type TuningStatus = "RUNNING" | "DONE" | "BUDGET_ENDED" | "STOPPED_NO_GAIN" | "NO_BUDGET" | "NOTHING_TO_TUNE" | "CANCELLED";

/** Why a slot has no choice. */
export type Undecided = {
  /** How many candidates the catalog holds for the slot on this machine. */
  candidates: number;
  /** The code of why. */
  cause: string;
  /**
   * Why the ranking kept them out, the commonest reason first. A candidate kept out for two
   * reasons is counted under both.
   */
  kept_out_for: KeptOutFor[];
  /**
   * The nearest intent for which the ranking offers a candidate for this slot, when nothing
   * met the intent that was asked for. It is named, never substituted: the plan is not made
   * for an intent the user did not ask for (D-F09-33).
   */
  nearest_intent?: Intent | null;
  /** The knowledge base's reason, when a brain abstained with one. */
  reason?: ReasonText | null;
};

/** One effect an undo kept. */
export type UndoKept = {
  /** The artifact, when what was kept is a stored file. */
  artifact?: KbRef | null;
  /** The files that hold it, relative to the state root. */
  files: string[];
  /** The record. */
  undo_ref: number;
};

/** How a step is undone. */
export type UndoKind = "auto" | "kept" | "declared" | "irreversible" | "none";

/** A record an undo left that the approved plan did not say it would (spec F15, D-F15-40). */
export type UndoLeft = {
  /** Why it cannot be undone, as its record says. */
  reason: string;
  /** The step that made the effect, when the record names it. */
  step?: StepRef | null;
  /** The record. */
  undo_ref: number;
};

/** The document of `GET /fire/v1/undo`. */
export type UndoList = {
  /** The runs that still have effects, newest first. */
  runs: UndoableRun[];
};

/**
 * What an undo did: the document `fire undo --json` prints, and the `result` of an undo the
 * local API carried (spec F15, D-F15-20 and D-F15-40; spec F12, D-F12-62; spec F01, D-F01-42).
 * One type, so the command and the route print one document.
 */
export type UndoReport = {
  /**
   * Why the undo is not whole, when it is not: `UNDO_FAILED` when a record could not be
   * applied, otherwise `UNDO_IRREVERSIBLE` when a record was left that the approved plan did
   * not say would be. Absent: the undo is whole, and the command exits 0.
   */
  reason?: ActionCode | null;
  /** The runs that were undone, newest first. */
  runs: RunUndone[];
};

/** The body of `POST /fire/v1/runs/{run_id}/undo`. */
export type UndoRequest = {
  /** Whether the model files the run fetched are removed too: `fire undo --models`. */
  models: boolean;
};

/** The record an undo stopped at. */
export type UndoStopped = {
  /** Why it could not be applied. */
  reason: string;
  /** The record. */
  undo_ref: number;
};

/** One run that still has effects. */
export type UndoableRun = {
  /** How many it keeps on purpose (model files). */
  kept: number;
  /** The size of the model files it keeps, in bytes. */
  kept_bytes: number;
  /** Whether the order of undoes lets this run be undone now: a later run may rest on it. */
  may_undo: boolean;
  /** How many of its undo records are still to be applied. */
  open: number;
  /** The run. */
  run_id: RunId;
};

/** One fact that is `null`, and why. */
export type UnknownFact = {
  /** Free text for a person. The only field of this record nothing may branch on. */
  detail?: string | null;
  /** The dotted path of the field from the root of the document, `gpus[0].compute.cuda_cc`. */
  fact: string;
  /** Why it is missing. */
  reason: UnknownReason;
};

/**
 * Why a fact is `null`.
 *
 * A sentence would be unusable for a knowledge-base predicate, so the reason is closed and the
 * free text goes in [`UnknownFact::detail`].
 */
export type UnknownReason = "not_implemented_on_platform" | "not_applicable" | "needs_admin" | "api_absent" | "api_failed" | "library_absent" | "file_absent" | "permission_denied" | "parse_failed" | "timed_out" | "not_measured" | "measurement_failed" | "skipped_on_battery" | "skipped_metered" | "skipped_offline" | "vendor_not_supported_yet";

/** Why an on-demand instance was last unloaded. */
export type UnloadCause = "idle" | "room" | "by_hand";

/** The last unload of an instance. */
export type Unloaded = {
  /** When it was asked. */
  at: Timestamp;
  /** Why. */
  cause: UnloadCause;
  /** With `room`: the model whose load needed the memory. Absent otherwise. */
  for_model?: KbRef | null;
};

/**
 * What a document shows of a tier candidate's build, wherever it shows one: a plan's chosen,
 * ranked and kept-out candidates, the catalogue, a slot's status (spec F12, D-F12-144).
 *
 * It is everything that is known of the file and nothing that is not: where it is on the hub
 * at which commit, its size and digest as the hub published them, what it says it was made
 * from, and its licence as the tier states it.
 */
export type Untested = {
  /** The architecture name its file declares. */
  architecture?: string | null;
  /** The repository it says it was made from. */
  base?: string | null;
  /** The file's size, as the hub published it. */
  bytes: number;
  /** The file's path in the repository. */
  file: string;
  /** Whether, and how, the hub gates the repository. */
  gated: CandidateGated;
  /** Its licence, as the tier states it, with the step its class asks. */
  licence: UntestedLicence;
  /** The curated model it is planned like: its base, or itself, is that model's repository. */
  like?: KbRef | null;
  /**
   * How often it is downloaded, 0 to 9 on the tier's own scale. An order for a list, never
   * a score of quality.
   */
  popularity: number;
  /** The day the tier was read from the hub. */
  read: string;
  /** The hub repository, `owner/name`. */
  repo: string;
  /** The commit its files were read at. */
  revision: string;
  /** The file's SHA-256, as the hub published it. */
  sha256: Sha256Hex;
};

/**
 * The licence of a tier candidate, as it is shown (spec F05, D-F05-42): the tier's own
 * sentence, the uploader's tag, the terms the knowledge base's table gives, what they restrict
 * in its words, and the step the release's policy asks of the class.
 */
export type UntestedLicence = {
  /** Present when the terms shown are the model's own and not the tag's, and says what told. */
  by?: LicenceBy | null;
  /**
   * What is said of every licence in the tier, word for word as the signed manifest holds
   * it. Absent in a release from before the sentence: none is then shown, and none made up.
   */
  claim?: string | null;
  /** The licence's class in the release's policy. */
  class: LicenceClass;
  /** Whether commercial use is allowed. */
  commercial: Commercial;
  /** The consents the class asks, beside the one every tier candidate asks. */
  consent?: ConsentFlag[];
  /** The class in a sentence, as the release's policy words it. */
  describe?: string | null;
  /** The licence of the model the candidate points to, where the tier names it. */
  model_licence?: string | null;
  /** With the tag `other`: the licence the repository's card names. */
  name?: string | null;
  /** The repository's own page, where the licence text is: the tier carries none. */
  page?: string | null;
  /** What it restricts, by the name of its class; `none` only for a permissive one. */
  restricted: Restriction;
  /** What the licence restricts, in the knowledge base's words. Absent on a permissive one. */
  says?: string | null;
  /** The licence the terms shown are those of. */
  spdx: string;
  /**
   * The step the class asks before a download. Absent: the release's policy has no row for
   * the class that this Fire reads, and the candidate is then not offered.
   */
  step?: LicenceUi | null;
  /** The hub's licence tag on the repository, as its uploader set it. */
  tag: string;
};

/**
 * An action, or a step, of a variant nobody has verified (spec F19, D-F19-78): its number, its
 * recipe and variant, and the variant's provenance as the signed release states it.
 */
export type Unverified = {
  /**
   * Its number: an action's in a list of actions, or a step's among a plan's steps, as the
   * policy was asked of them (D-F19-85). A review keeps steps.
   */
  n: number;
  /**
   * What the release states of the variant: `derived`. Absent: the release states nothing of
   * it (it holds no such recipe or variant, or the recipe does not read), which is not
   * `verified` either.
   */
  provenance?: ProvenanceStatus | null;
  /** The recipe it comes from. */
  recipe: KbRef;
  /** The variant. */
  variant: string;
};

/** What applies to an available release (D-F17-38). */
export type UpdateApplies = "ask" | "auto" | "notice" | "refused";

/** The body of `POST /fire/v1/update/apply` (spec F17, D-F17-46). */
export type UpdateApplyRequest = {
  /** Apply a release that changes the state root's layout (`fire update --allow-layout`). */
  allow_layout: boolean;
  /** Apply a release that is not newer (`fire update --downgrade`). */
  downgrade: boolean;
  /** The sequence of the release the person was shown; another newest one is refused. */
  sequence: number;
};

/** The body of `POST /fire/v1/update/channel`. */
export type UpdateChannelRequest = {
  /** The channel to follow. */
  channel: Channel;
};

/** The body of `POST /fire/v1/update/commit`. */
export type UpdateCommitRequest = {
  /** The sequence on probation. */
  sequence: number;
};

/** Why a check or an update failed. */
export type UpdateFailure = {
  /** When. */
  at: Timestamp;
  /** A sentence for a person. */
  message: string;
  /** The reason code (spec F17 §9.6). */
  reason: string;
};

/** One line of `update/history.jsonl`: one attempt (D-F17-45). */
export type UpdateHistoryLine = {
  /** When it ended. */
  at: Timestamp;
  /** The channel. */
  channel: Channel;
  /** The version running before. */
  from: string;
  /** How the install was made. */
  method: InstallMethod;
  /** How it ended. */
  outcome: UpdateOutcome;
  /** Why, when it did not commit: a reason code. */
  reason?: string | null;
  /** The release's sequence. */
  sequence: number;
  /** The version tried. */
  to: string;
  /** How its documents were trusted. */
  trust: ReleaseTrust;
};

/** Who applies a new release of Fire. */
export type UpdateMode = "ask" | "auto_patch" | "managed";

/** The update mode: its value and whether this server changes it. */
export type UpdateModeSetting = {
  /**
   * Whether the controller the machine is attached to holds it (spec F19, D-F19-19): it is
   * then shown with no control, and a change of it is `409 SETTING_MANAGED`.
   */
  managed?: boolean;
  /** The mode in force. */
  value: UpdateMode;
  /** Whether `POST /fire/v1/settings` changes it here. */
  writable: boolean;
};

/** What a person may ask of the update now. */
export type UpdateOffer = "check" | "apply" | "channel";

/** How an update attempt ended. */
export type UpdateOutcome = "committed" | "rolled_back" | "rollback_failed" | "refused" | "preflight_failed" | "cancelled";

/** Where an update stands. */
export type UpdatePhase = "downloading" | "preflight" | "swapping" | "probation" | "rolling_back" | "restart_needed";

/** An update being carried out. */
export type UpdateProgress = {
  /** When the probation ends, during one. */
  deadline?: Timestamp | null;
  /** Where it stands. */
  phase: UpdatePhase;
  /** The release. */
  sequence: number;
};

/** `GET /fire/v1/update`: what an update stands at (spec F17, D-F17-46; F14's `AR-F12-F14-9`). */
export type UpdateStatus = {
  /** The newest release verified, and what applies to it. */
  available?: AvailableRelease | null;
  /** The channel followed. */
  channel: Channel;
  /** Whether the server checks by itself (`updates.check`). */
  checks: boolean;
  /** The helper, against this release's. */
  helper: HelperSummary;
  /** An update being carried out. */
  in_progress?: UpdateProgress | null;
  /** How this install was made, and whether it may update itself. */
  install: InstallSummary;
  /** When the last check ended. */
  last_check?: Timestamp | null;
  /** Why the last check failed, when it did. */
  last_error?: UpdateFailure | null;
  /** How the last attempt ended. */
  last_outcome?: UpdateHistoryLine | null;
  /** Who applies a new release. */
  mode: UpdateMode;
  /** When the next check is due, when the server checks by itself. */
  next_check?: Timestamp | null;
  /** What may be asked now, in this order: `check`, `apply`, `channel`. */
  offers: UpdateOffer[];
  /** The release running now. */
  running: RunningRelease;
};

/** Who applies a release while attached. */
export type UpdatesPolicy = "self" | "managed";

/** How a request carries the per-start secret to a service. */
export type UpstreamAuth = "none" | "bearer";

/**
 * Memory available for model weights, as the rules compute it: one entry per placement, each
 * with the value as memory stands now and the value from the total minus the rules' headroom
 * (architecture §5, rule 7).
 */
export type UsableModelMemory = {
  /** On the best device. */
  best_gpu: NowNominal;
  /** In main memory. */
  cpu_ram: NowNominal;
  /** On a shared-memory machine, where there is one pool rather than two. */
  unified: NowNominal;
};

/** One model on one UTC day (D-F18-23, `AR-F18-F14-2`). */
export type UsageDay = {
  /** The completion tokens engines stated. Absent: none stated a count. */
  completion_tokens?: number | null;
  /** The UTC day, `yyyy-mm-dd`. */
  date: string;
  /** Requests answered `4xx`, `5xx` or with an engine's error. */
  errors: number;
  /** The id the model is served under. */
  model: string;
  /** The prompt tokens engines stated. Absent: none stated a count. */
  prompt_tokens?: number | null;
  /** Requests, of every class. */
  requests: number;
  /** Generation speed, in tokens per second. Absent: no answer gave one. */
  tg_tps?: Quantiles | null;
  /** The engine's time to its first byte, in milliseconds. Absent: no request reached one. */
  ttft_ms?: Quantiles | null;
};

/** `GET /fire/v1/usage` (D-F18-23). */
export type UsageDocument = {
  /** Each day and model, in date order, then the order of `active.json`. */
  days: UsageDay[];
  /** How many days of minutes are kept (`telemetry.minutes_days`). */
  kept_days: number;
};

/** Whether the system's code-integrity policy covers programs (spec F02, D-F02-79). */
export type UserModeIntegrity = "off" | "audit" | "enforced";

/**
 * What a candidate scored: a weighted geometric mean of the terms that every ranked candidate has.
 *
 * A term that some candidates lack takes part in **no** candidate's score, so that a model is
 * never ranked up or down for having been measured: every score of one ranking is over the same
 * terms. The term's value is still shown on the candidates that have it.
 */
export type Utility = {
  /**
   * Whether every term the policy weighs took part in the score. False while a term is not
   * computed, or was left out because some candidate lacks it; the ranking's problems say
   * which.
   */
  complete: boolean;
  /** The fidelity term. Not computed in this milestone. */
  fidelity?: UtilityTerm | null;
  /** The quality term, when the model's quality for the task is known and the policy weighs it. */
  quality?: UtilityTerm | null;
  /**
   * The score. Comparable between the candidates of one ranking only. Absent when no weighted
   * term could be compared.
   */
  score?: number | null;
  /** The speed term. */
  speed?: UtilityTerm | null;
};

/** One term of the utility. */
export type UtilityTerm = {
  /**
   * Whether the term took part in the score. False for a term some other candidate of the
   * ranking lacks.
   */
  compared: boolean;
  /** The term's value. */
  value: number;
  /** Its weight, from the intents policy. */
  weight: number;
};

/** Whether one file fits on one volume. */
export type VolumeFit = {
  /** Whether the file fits. Absent when the free space is not known. */
  fits?: boolean | null;
  /**
   * Free space left once the file is there. Absent when it does not fit or the free space is
   * not known.
   */
  free_after_bytes?: number | null;
  /** Free space as the probe reported it. */
  free_bytes?: number | null;
  /** What Fire keeps on it. */
  holds: StorageRole[];
  /** The volume's stable device id. */
  id: string;
  /** Its mount point. */
  mount: string;
  /**
   * Whether the volume can be written at all: false for one the probe reports as read-only.
   * Absent when the probe could not tell.
   */
  writable?: boolean | null;
};

/** What a setup run waits for. */
export type Waiting = "approval" | "question" | "reboot" | "brain";

/** One coded warning, optionally about one device. */
export type Warning = {
  /** What was observed. */
  code: WarningCode;
  /** Free text for a person. Nothing branches on it. */
  detail?: string | null;
  /** The device it is about, where it is about one. */
  device_id?: DeviceId | null;
};

/**
 * Something the probe observed that a knowledge-base article may key on.
 *
 * Not one of these says a value is too small, too old or insufficient: that is the knowledge
 * base's decision, over these facts (spec F02, D-F02-9).
 */
export type WarningCode = "ON_BATTERY" | "BATTERY_SAVER_ON" | "THERMAL_THROTTLING" | "DISPLAY_ADAPTER_IGNORED" | "GPU_DRIVES_DISPLAY" | "PCIE_LINK_BELOW_MAX" | "DRIVER_LIBRARY_MISMATCH" | "DRIVER_NOT_LOADED" | "HYPERVISOR_PRESENT" | "INSIDE_VM" | "INSIDE_CONTAINER" | "INSIDE_WSL" | "RUNNING_TRANSLATED" | "MEMORY_LIMITED_BY_CGROUP" | "MEASURED_BANDWIDTH_BELOW_HALF_THEORETICAL" | "MODEL_STORE_UNREADABLE" | "METERED_NETWORK" | "OFFLINE" | "DEVICE_ID_NOT_STABLE" | "PROBE_READER_TIMED_OUT" | "PROBE_BUDGET_EXCEEDED";

/**
 * What a model was seen to hold beyond its weights, its engine's buffers and the working-set
 * terms the knowledge base publishes, for one engine, backend and model (spec F06,
 * D-F06-72): the figure that replaces the proposal terms of the model's working set.
 */
export type WorkingSetCalibration = {
  /** The backend. Absent: the candidate stated none. */
  backend?: Backend | null;
  /** What replaces the proposal terms, in bytes: the largest of the observations. */
  bytes: number;
  /** The engine. */
  engine: KbRef;
  /** The model. */
  model: KbRef;
  /** Every observation, oldest first. At least one. */
  observations: BufferObservation[];
};

/**
 * One term of a model's working set as it was planned: how much, and where the figure came
 * from (spec F06, D-F06-67). Kept apart, as an engine's buffer terms are.
 */
export type WorkingSetEvidence = {
  /** What the term rests on. */
  basis: BufferBasis;
  /**
   * The term for this plan, in bytes: its size, or its bytes per pixel times the plan's
   * pixels (and frames).
   */
  bytes: number;
  /** The model entry that states the term. */
  model: KbRef;
  /** What the knowledge base says of the term. */
  note?: string | null;
  /** The term's id in the entry. */
  term: string;
};

/**
 * One term of a model's working set, in one of two shapes: a fixed size (`gib`), or a size per
 * pixel (`bytes_per_pixel`) times the plan's pixels, and its frames for a video (spec F06,
 * D-F06-67; D-K07-22). The schema allows exactly one of the two; a reader checks it again.
 */
export type WorkingSetTerm = {
  /** What the term rests on. */
  basis: BufferBasis;
  /** Bytes per pixel of one image or frame. */
  bytes_per_pixel?: number | null;
  /** A fixed size, in gibibytes. */
  gib?: number | null;
  /** The term's name. */
  id: string;
  /** What the knowledge base says of the term. Required of a proposal: what it rests on. */
  note?: string | null;
  /**
   * For a measured term: how many recorded loads the figure rests on, at least one. Absent
   * for every other basis.
   */
  rows?: number | null;
  [name: string]: unknown;
};

/** One workload, in the release's words. */
export type Workload = {
  /** Its id: what `--workload` and a run request take. */
  id: string;
  /** The working context every plan for it reserves. */
  min_context?: number | null;
  /** Whether a model must state that it calls tools. Absent: it need not. */
  requires_tools?: boolean;
  /** How many sequences every plan for it serves at once. */
  sequences?: number | null;
  /** One sentence for a person, where the release states one (`KR-63`). */
  summary?: string | null;
  /** The task its quality is judged on. */
  task?: string | null;
  /** Its name for a person, where the release states one (`KR-63`). */
  title?: string | null;
};

export type WorkloadSlug = string;

/**
 * The document of `GET /fire/v1/workloads`: what a model can be for, as the release in use
 * defines it (spec F06, D-F06-44; `KR-63`).
 */
export type Workloads = {
  /** The workload a run that names none is planned for. Absent in a release that marks none. */
  default?: string | null;
  /** Every workload, in the release's order. Empty for a release from before them. */
  workloads: Workload[];
};

/** Who holds the single-writer lock. */
export type Writer = "self" | "other";

/** The Windows Subsystem for Linux, from either side of it. */
export type WslFacts = {
  /** Whether the subsystem is installed, seen from Windows. */
  available: boolean | null;
  /** The guests, seen from Windows. */
  guests: string[];
  /** Whether this process is inside a guest. */
  inside: boolean;
};

/** Every route that answers `GET` with a JSON document, and the document it returns. */
export interface Routes {
  /** What is set up: `active.json`, as it was written. `not_found` while nothing is. */
  "/fire/v1/active": ActiveConfig;
  /** The attachment to a controller and the policy in force, each part with where it comes from; `attached: false` with the policy when there is none. Never the controller token or its digest. */
  "/fire/v1/attachment": AttachmentView;
  /** The newest 500 records of `bench/results.jsonl`, in the order written, each as stored, and how many the file holds. */
  "/fire/v1/benchmarks": Benchmarks;
  /** The brains the knowledge base offers and the one chosen: what `fire brain list --json` prints. */
  "/fire/v1/brain": BrainList;
  /** What this machine serves now, model by model, in the order of `active.json`: its residency, whether it serves, its context, the plan's estimate and its newest benchmark record. */
  "/fire/v1/capabilities": ServedCapabilities;
  /** The model catalog of the release in use, as the knowledge base wrote it. */
  "/fire/v1/catalog": Catalog;
  /** The catalog judged for this machine: the estimator's ranking for a slot and an intent, as a run asks for it. */
  "/fire/v1/catalog/models": Ranking;
  /** The release's model candidates, which nobody here has run, listed as `fire models --untested` lists them: the most downloaded first, each with its licence as the knowledge base states it. Nothing is ranked, and nothing is fetched. */
  "/fire/v1/catalog/untested": Listing;
  /** Where the knowledge base stands: what `fire kb status --json` prints. */
  "/fire/v1/kb": KbStatus;
  /** The model endpoint's keys, as `fire keys list --json` prints them: never a key's text. */
  "/fire/v1/keys": KeyList;
  /** The machine profile: what `fire probe --json` prints. */
  "/fire/v1/machine": MachineProfile;
  /** What a setup measured on this machine: `machine/calibration.json`, as stored. `not_found` until one exists. */
  "/fire/v1/machine/calibration": Calibration;
  /** The hardware class the knowledge base derives for this machine: what `fire kb class --json` prints. */
  "/fire/v1/machine/class": HardwareClass;
  /** What the store keeps, file by file: its size, the artifacts it is, the slots that serve it and the runs whose undo would remove it. */
  "/fire/v1/models": StoreInventory;
  /** This description of the API. */
  "/fire/v1/openapi.json": { [name: string]: unknown };
  /** The model endpoint's ledger: each device's budget and what is held there, and each model's instance with what it holds and why it is or is not loaded. */
  "/fire/v1/residency": ResidencyView;
  /** Every run of the state root, each as its `run.json` holds it. */
  "/fire/v1/runs": RunList;
  /** One run, as its `run.json` holds it. */
  "/fire/v1/runs/{run_id}": RunRecord;
  /** What the benchmark measured in one run: its records of `bench/results.jsonl`, each as written. Empty when it has measured nothing. */
  "/fire/v1/runs/{run_id}/bench": RunBench;
  /** The newest records of one run's journal, as its `journal.jsonl` holds them. */
  "/fire/v1/runs/{run_id}/journal": RunJournal;
  /** The current plan of one run, as its `plan.json` holds it. */
  "/fire/v1/runs/{run_id}/plan": Plan;
  /** The review of one run, as its `review.json` holds it: the document `fire plan --json` printed. */
  "/fire/v1/runs/{run_id}/review": Review;
  /** What one run's tuning tried, measured and kept, as its `tuning.json` holds it. `not_found` until the run has tuned. */
  "/fire/v1/runs/{run_id}/tuning": Tuning;
  /** Every engine instance this server's starter owns, as it last saw them: state, process and port. Empty when it owns none. */
  "/fire/v1/services": Services;
  /** The newest lines of what one engine instance this server owns printed, each as it is in its log: captured, bounded and redacted by the launcher. */
  "/fire/v1/services/{service_id}/logs": ServiceLog;
  /** What a person may set on the dashboard, each with whether this server changes it. */
  "/fire/v1/settings": Settings;
  /** Whether anonymous benchmark results are shared, when the switch was shown and decided, what is shared, how many rows are queued, the last exchange and the next attempt: what `fire share status --json` prints. */
  "/fire/v1/sharing": SharingStatus;
  /** Each envelope the next send would post, as the exact string and its SHA-256, and each benchmark that will not be sent with its code: what `fire share preview --json` prints. */
  "/fire/v1/sharing/preview": SharePreview;
  /** Every exchange with the stats ingest, newest first: the body as it was sent, its digest, the records it carried, the status and the answer. */
  "/fire/v1/sharing/receipts": Receipts;
  /** What this Fire is, what state it is in and what its API serves. */
  "/fire/v1/status": Status;
  /** One series between `from` and `to`, of a card (`device`) or a model (`model`) where the metric is one's: from the samples for a short recent range, from the minutes otherwise, at most 2000 points; a moment with no figure is left out. */
  "/fire/v1/telemetry/series": SeriesDocument;
  /** The runs that still have effects, newest first, and which may be undone now. */
  "/fire/v1/undo": UndoList;
  /** Fire's own update: the mode and the channel, the release running, the last check and what it found, an update in progress, the last outcome, how Fire was installed and what may be asked now. */
  "/fire/v1/update": UpdateStatus;
  /** The model endpoint's requests per UTC day and model: counts, errors, the tokens engines stated, the first byte and the generation speed read from buckets. */
  "/fire/v1/usage": UsageDocument;
  /** What a model can be for, as the release in use defines it, in its order. */
  "/fire/v1/workloads": Workloads;
}

/** The query each route takes. A route that is not named here takes none. */
export interface Queries {
  "/fire/v1/catalog/models": { slot: Slot; intent: Intent; model?: string; workload?: string; device?: string };
  "/fire/v1/catalog/untested": { search?: string; limit?: string };
  "/fire/v1/sharing/receipts": { limit?: string };
  "/fire/v1/telemetry": { cursor?: string; limit?: string };
  "/fire/v1/telemetry/series": { metric: SeriesMetric; device?: string; model?: string; from?: string; to?: string };
  "/fire/v1/usage": { days?: string };
}

/** Every route that answers `GET`: what it sends, the schema of its document, and the parameters of its path and its query. */
export const routes = {
  "/fire/v1/active": { content: "application/json", schema: "ActiveConfig", parameters: [], query: [] },
  "/fire/v1/attachment": { content: "application/json", schema: "AttachmentView", parameters: [], query: [] },
  "/fire/v1/benchmarks": { content: "application/json", schema: "Benchmarks", parameters: [], query: [] },
  "/fire/v1/brain": { content: "application/json", schema: "BrainList", parameters: [], query: [] },
  "/fire/v1/capabilities": { content: "application/json", schema: "ServedCapabilities", parameters: [], query: [] },
  "/fire/v1/catalog": { content: "application/json", schema: "Catalog", parameters: [], query: [] },
  "/fire/v1/catalog/models": { content: "application/json", schema: "Ranking", parameters: [], query: [{ name: "slot", required: true, words: ["text","embeddings","rerank","stt","tts","image","video","realtime"], pattern: null }, { name: "intent", required: true, words: ["fastest","faster","balanced","smarter","smartest"], pattern: null }, { name: "model", required: false, words: null, pattern: "^[A-Za-z0-9._-]{1,128}$" }, { name: "workload", required: false, words: null, pattern: "^[a-z0-9-]{1,48}$" }, { name: "device", required: false, words: null, pattern: "^[a-z0-9:.#-]{1,128}$" }] },
  "/fire/v1/catalog/untested": { content: "application/json", schema: "Listing", parameters: [], query: [{ name: "search", required: false, words: null, pattern: "^([A-Za-z0-9._/-]|%2[Ff]|%20|[+]){1,200}$" }, { name: "limit", required: false, words: null, pattern: "^([1-9][0-9]{0,2}|1000)$" }] },
  "/fire/v1/events": { content: "text/event-stream", schema: null, parameters: [], query: [] },
  "/fire/v1/kb": { content: "application/json", schema: "KbStatus", parameters: [], query: [] },
  "/fire/v1/keys": { content: "application/json", schema: "KeyList", parameters: [], query: [] },
  "/fire/v1/machine": { content: "application/json", schema: "MachineProfile", parameters: [], query: [] },
  "/fire/v1/machine/calibration": { content: "application/json", schema: "Calibration", parameters: [], query: [] },
  "/fire/v1/machine/class": { content: "application/json", schema: "HardwareClass", parameters: [], query: [] },
  "/fire/v1/metrics": { content: "text/plain; version=0.0.4; charset=utf-8", schema: null, parameters: [], query: [] },
  "/fire/v1/models": { content: "application/json", schema: "StoreInventory", parameters: [], query: [] },
  "/fire/v1/openapi.json": { content: "application/json", schema: null, parameters: [], query: [] },
  "/fire/v1/residency": { content: "application/json", schema: "ResidencyView", parameters: [], query: [] },
  "/fire/v1/runs": { content: "application/json", schema: "RunList", parameters: [], query: [] },
  "/fire/v1/runs/{run_id}": { content: "application/json", schema: "RunRecord", parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }], query: [] },
  "/fire/v1/runs/{run_id}/bench": { content: "application/json", schema: "RunBench", parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }], query: [] },
  "/fire/v1/runs/{run_id}/journal": { content: "application/json", schema: "RunJournal", parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }], query: [] },
  "/fire/v1/runs/{run_id}/plan": { content: "application/json", schema: "Plan", parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }], query: [] },
  "/fire/v1/runs/{run_id}/review": { content: "application/json", schema: "Review", parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }], query: [] },
  "/fire/v1/runs/{run_id}/tuning": { content: "application/json", schema: "Tuning", parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }], query: [] },
  "/fire/v1/services": { content: "application/json", schema: "Services", parameters: [], query: [] },
  "/fire/v1/services/{service_id}/logs": { content: "application/json", schema: "ServiceLog", parameters: [{ name: "service_id", pattern: "^svc_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }], query: [] },
  "/fire/v1/settings": { content: "application/json", schema: "Settings", parameters: [], query: [] },
  "/fire/v1/sharing": { content: "application/json", schema: "SharingStatus", parameters: [], query: [] },
  "/fire/v1/sharing/preview": { content: "application/json", schema: "SharePreview", parameters: [], query: [] },
  "/fire/v1/sharing/receipts": { content: "application/json", schema: "Receipts", parameters: [], query: [{ name: "limit", required: false, words: null, pattern: "^[1-9][0-9]{0,3}$" }] },
  "/fire/v1/status": { content: "application/json", schema: "Status", parameters: [], query: [] },
  "/fire/v1/telemetry": { content: "application/x-ndjson", schema: null, parameters: [], query: [{ name: "cursor", required: false, words: null, pattern: "^[0-9]{1,20}$" }, { name: "limit", required: false, words: null, pattern: "^[1-9][0-9]{0,3}$" }] },
  "/fire/v1/telemetry/series": { content: "application/json", schema: "SeriesDocument", parameters: [], query: [{ name: "metric", required: true, words: ["cpu.busy_percent","memory.available_bytes","memory.total_bytes","device.utilization_percent","device.memory_used_bytes","device.memory_total_bytes","device.temperature_celsius","device.power_watts","storage.models_free_bytes","usage.requests","usage.completion_tokens","usage.first_byte_ms.p50","usage.generation_tps.p50"], pattern: null }, { name: "device", required: false, words: null, pattern: "^[A-Za-z0-9:.#_-]{1,128}$" }, { name: "model", required: false, words: null, pattern: "^[A-Za-z0-9:.#_-]{1,128}$" }, { name: "from", required: false, words: null, pattern: "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}(:|%3A)[0-9]{2}(:|%3A)[0-9]{2}([.][0-9]{1,3})?Z$" }, { name: "to", required: false, words: null, pattern: "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}(:|%3A)[0-9]{2}(:|%3A)[0-9]{2}([.][0-9]{1,3})?Z$" }] },
  "/fire/v1/undo": { content: "application/json", schema: "UndoList", parameters: [], query: [] },
  "/fire/v1/update": { content: "application/json", schema: "UpdateStatus", parameters: [], query: [] },
  "/fire/v1/usage": { content: "application/json", schema: "UsageDocument", parameters: [], query: [{ name: "days", required: false, words: null, pattern: "^[1-9][0-9]{0,3}$" }] },
  "/fire/v1/workloads": { content: "application/json", schema: "Workloads", parameters: [], query: [] },
} as const;

/** Every route that answers `POST` but the two that hand out a token: the body it takes (`null`: none) and the document it answers with. */
export interface Writes {
  /** Attaches this machine to a controller, as `fire attach --request` does: answers the view and the controller token, shown this once. Refused while attached (`ALREADY_ATTACHED`); a retry with the same key is refused and shows no token. */
  "/fire/v1/attachment": { body: AttachmentRequest; answer: Attached };
  /** Changes the attachment: labels replaced whole, the policy's parts given replaced and a part given as `null` back to the person's setting, the extra address closed with `null`. Recorded with the token that asked. */
  "/fire/v1/attachment/change": { body: AttachmentChange; answer: AttachmentView };
  /** Gives the controller a new token, shown this once; the old one ends at once. */
  "/fire/v1/attachment/controller-token": { body: null; answer: ControllerToken };
  /** Ends the attachment: the keys the controller made are revoked and its token ends; the policy in force is the person's settings again. Not attached: the same answer. */
  "/fire/v1/attachment/detach": { body: null; answer: AttachmentView };
  /** Starts signing in with a code the person types elsewhere. Followed as an operation; no token is ever in an answer. */
  "/fire/v1/auth/device": { body: null; answer: Operation };
  /** Signs this machine out, as `fire auth logout` does. */
  "/fire/v1/auth/sign-out": { body: null; answer: SignedOut };
  /** Chooses the brain, as `fire brain set` does. */
  "/fire/v1/brain/selection": { body: BrainChoice; answer: BrainSelection };
  /** Fetches and checks the model candidates of the release in use: the archive beside the release, against the hash its signed manifest names. No release is synced. A release with no candidates is a failed operation (`CANDIDATES_NONE`). Followed as an operation. Nothing else fetches them. */
  "/fire/v1/kb/candidates": { body: null; answer: Operation };
  /** Syncs the knowledge base, as `fire kb sync` does. Followed as an operation. */
  "/fire/v1/kb/sync": { body: null; answer: Operation };
  /** Makes a key for the model endpoint, as `fire keys create` does. Its text is in this answer and in nothing else, ever. */
  "/fire/v1/keys": { body: KeyRequest; answer: NewKey };
  /** Revokes a key, as `fire keys revoke` does. */
  "/fire/v1/keys/{key_id}/revoke": { body: null; answer: KeyShown };
  /** Measures this machine and saves its profile, as `fire probe --save` does. Followed as an operation. */
  "/fire/v1/machine/profile": { body: null; answer: Operation };
  /** Loads a model that is set up, as a request for it would: subject to the ledger. Answered once the load is asked; followed on `GET /fire/v1/residency`. */
  "/fire/v1/models/{model}/load": { body: null; answer: ResidencyView };
  /** Unloads a model; a model kept loaded stays unloaded until it is loaded by hand or the server starts again. Answered once the unload is asked. */
  "/fire/v1/models/{model}/unload": { body: null; answer: ResidencyView };
  /** Starts a setup run that plans to its review for the saved profile, as `fire plan` does. A request with the key of a run that exists answers that run. */
  "/fire/v1/runs": { body: RunRequest; answer: RunRecord };
  /** Answers the question card a run waits on; the run is carried on to its review. */
  "/fire/v1/runs/{run_id}/answers": { body: AnswerRequest; answer: RunRecord };
  /** Approves the action list whose digest is given, with the consents, and carries the run out. */
  "/fire/v1/runs/{run_id}/approval": { body: ApprovalRequest; answer: RunRecord };
  /** Cancels a run; it ends `CANCELLED`. */
  "/fire/v1/runs/{run_id}/cancel": { body: null; answer: RunRecord };
  /** Picks a model for one slot of a run in review; the review is written again. */
  "/fire/v1/runs/{run_id}/picks": { body: PickRequest; answer: RunRecord };
  /** Asks the helper to restart the machine for a run that waits for one and was granted S4. */
  "/fire/v1/runs/{run_id}/restart": { body: null; answer: RunRecord };
  /** Carries an interrupted or waiting run on, as `fire setup --resume` does. */
  "/fire/v1/runs/{run_id}/resume": { body: null; answer: RunRecord };
  /** Undoes a run, as `fire undo <run>` does. Followed as an operation. */
  "/fire/v1/runs/{run_id}/undo": { body: UndoRequest; answer: Operation };
  /** Stops a running engine instance and starts it again. Answered once both are asked. */
  "/fire/v1/services/{service_id}/restart": { body: null; answer: ResidencyView };
  /** Starts an engine instance that is not running: its model is loaded, subject to the ledger. Answered once the start is asked. */
  "/fire/v1/services/{service_id}/start": { body: null; answer: ResidencyView };
  /** Stops a running engine instance; it stays stopped until it is started or the server starts again. Answered once the stop is asked. */
  "/fire/v1/services/{service_id}/stop": { body: null; answer: ResidencyView };
  /** Changes one or more settings by name, each by its owner's rule; answers the settings as they read now. */
  "/fire/v1/settings": { body: SettingsChange; answer: Settings };
  /** Sets the sharing of anonymous benchmark results on or off, as `fire share on|off` does: the first choice records that the switch was shown; on shares what is measured from now on, off stops at once and what was queued is never sent. */
  "/fire/v1/sharing": { body: SharingSwitch; answer: SharingStatus };
  /** Sends what is queued now, as `fire share send` does. Followed as an operation of kind `share`; each exchange leaves a receipt. */
  "/fire/v1/sharing/send": { body: null; answer: Operation };
  /** Asks the server to end in order. Accepts the admin token only, never a session. Takes no body. Served where `api_features` names `shutdown`. */
  "/fire/v1/shutdown": { body: null; answer: Ending };
  /** Applies the release the update document offers, by its sequence, as `fire update` does: verified, run once, swapped, then watched. Followed as an operation; refused while updates are managed and while a run is carried. */
  "/fire/v1/update/apply": { body: UpdateApplyRequest; answer: Operation };
  /** Follows another channel from now on, as `fire update --channel` does, without checking it. */
  "/fire/v1/update/channel": { body: UpdateChannelRequest; answer: UpdateStatus };
  /** Checks for a new release of Fire, as `fire update --check` does. Followed as an operation; refused while updates are managed. */
  "/fire/v1/update/check": { body: null; answer: Operation };
  /** The watchdog's: keeps the release on probation once it serves what was ready. Refused for any sequence but that one. */
  "/fire/v1/update/commit": { body: UpdateCommitRequest; answer: UpdateStatus };
}

/** Every writing route: its body's schema, its answer's schema, the answers that are a document, its idempotency key, and the parameters of its path. */
export const writes = {
  "/fire/v1/attachment": { body: "AttachmentRequest", answer: "Attached", answers: [201], idempotencyKey: { required: true, pattern: "^[A-Za-z0-9_-]{16,64}$" }, parameters: [] },
  "/fire/v1/attachment/change": { body: "AttachmentChange", answer: "AttachmentView", answers: [200], idempotencyKey: null, parameters: [] },
  "/fire/v1/attachment/controller-token": { body: null, answer: "ControllerToken", answers: [201], idempotencyKey: { required: true, pattern: "^[A-Za-z0-9_-]{16,64}$" }, parameters: [] },
  "/fire/v1/attachment/detach": { body: null, answer: "AttachmentView", answers: [200], idempotencyKey: null, parameters: [] },
  "/fire/v1/auth/device": { body: null, answer: "Operation", answers: [200, 202], idempotencyKey: null, parameters: [] },
  "/fire/v1/auth/sign-out": { body: null, answer: "SignedOut", answers: [200], idempotencyKey: null, parameters: [] },
  "/fire/v1/brain/selection": { body: "BrainChoice", answer: "BrainSelection", answers: [200], idempotencyKey: null, parameters: [] },
  "/fire/v1/kb/candidates": { body: null, answer: "Operation", answers: [200, 202], idempotencyKey: null, parameters: [] },
  "/fire/v1/kb/sync": { body: null, answer: "Operation", answers: [200, 202], idempotencyKey: null, parameters: [] },
  "/fire/v1/keys": { body: "KeyRequest", answer: "NewKey", answers: [201], idempotencyKey: { required: true, pattern: "^[A-Za-z0-9_-]{16,64}$" }, parameters: [] },
  "/fire/v1/keys/{key_id}/revoke": { body: null, answer: "KeyShown", answers: [200], idempotencyKey: null, parameters: [{ name: "key_id", pattern: "^key_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/machine/profile": { body: null, answer: "Operation", answers: [200, 202], idempotencyKey: null, parameters: [] },
  "/fire/v1/models/{model}/load": { body: null, answer: "ResidencyView", answers: [202], idempotencyKey: null, parameters: [{ name: "model", pattern: "^[A-Za-z0-9._-]{1,128}$" }] },
  "/fire/v1/models/{model}/unload": { body: null, answer: "ResidencyView", answers: [202], idempotencyKey: null, parameters: [{ name: "model", pattern: "^[A-Za-z0-9._-]{1,128}$" }] },
  "/fire/v1/runs": { body: "RunRequest", answer: "RunRecord", answers: [200, 202], idempotencyKey: { required: true, pattern: "^[A-Za-z0-9_-]{16,64}$" }, parameters: [] },
  "/fire/v1/runs/{run_id}/answers": { body: "AnswerRequest", answer: "RunRecord", answers: [200, 202], idempotencyKey: null, parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/runs/{run_id}/approval": { body: "ApprovalRequest", answer: "RunRecord", answers: [200, 202], idempotencyKey: null, parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/runs/{run_id}/cancel": { body: null, answer: "RunRecord", answers: [200, 202], idempotencyKey: null, parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/runs/{run_id}/picks": { body: "PickRequest", answer: "RunRecord", answers: [200, 202], idempotencyKey: null, parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/runs/{run_id}/restart": { body: null, answer: "RunRecord", answers: [200, 202], idempotencyKey: null, parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/runs/{run_id}/resume": { body: null, answer: "RunRecord", answers: [200, 202], idempotencyKey: null, parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/runs/{run_id}/undo": { body: "UndoRequest", answer: "Operation", answers: [200, 202], idempotencyKey: null, parameters: [{ name: "run_id", pattern: "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/services/{service_id}/restart": { body: null, answer: "ResidencyView", answers: [202], idempotencyKey: null, parameters: [{ name: "service_id", pattern: "^svc_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/services/{service_id}/start": { body: null, answer: "ResidencyView", answers: [202], idempotencyKey: null, parameters: [{ name: "service_id", pattern: "^svc_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/services/{service_id}/stop": { body: null, answer: "ResidencyView", answers: [202], idempotencyKey: null, parameters: [{ name: "service_id", pattern: "^svc_[0-7][0-9A-HJKMNP-TV-Z]{25}$" }] },
  "/fire/v1/settings": { body: "SettingsChange", answer: "Settings", answers: [200], idempotencyKey: null, parameters: [] },
  "/fire/v1/sharing": { body: "SharingSwitch", answer: "SharingStatus", answers: [200], idempotencyKey: null, parameters: [] },
  "/fire/v1/sharing/send": { body: null, answer: "Operation", answers: [200, 202], idempotencyKey: null, parameters: [] },
  "/fire/v1/shutdown": { body: null, answer: "Ending", answers: [202], idempotencyKey: null, parameters: [] },
  "/fire/v1/update/apply": { body: "UpdateApplyRequest", answer: "Operation", answers: [200, 202], idempotencyKey: null, parameters: [] },
  "/fire/v1/update/channel": { body: "UpdateChannelRequest", answer: "UpdateStatus", answers: [200], idempotencyKey: null, parameters: [] },
  "/fire/v1/update/check": { body: null, answer: "Operation", answers: [200, 202], idempotencyKey: null, parameters: [] },
  "/fire/v1/update/commit": { body: "UpdateCommitRequest", answer: "UpdateStatus", answers: [200], idempotencyKey: null, parameters: [] },
} as const;

/** A route the page may write to. */
export type WritingRoute = keyof typeof writes;
