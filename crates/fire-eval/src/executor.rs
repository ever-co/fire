// SPDX-License-Identifier: Apache-2.0
//! The simulated executor (spec F09, D-F09-28).
//!
//! It carries a plan out on a machine that does not exist. Nothing is fetched, written or
//! started: the plan's downloads are charged to a simulated disk, its memory to simulated
//! devices, and every identifier it names is looked up in the release it claims to come from.
//! What comes back is what the machine would hold afterwards and every reason the plan could not
//! have been carried out.
//!
//! It is the harness's oracle, so it is written against the release and the profile **alone**
//! and shares no code with the machine's own hard-constraint check. Two pieces of code that
//! agree because one calls the other prove nothing. Its bounds are deliberately physical — the
//! memory a device has, the bytes a volume has free — and not the knowledge base's margins: a
//! plan inside the margins the estimator applied is inside these, and a plan outside these could
//! not have run whatever the margins were.
//!
//! In M3 the same executor is what `EXECUTE` runs against, with failures injected.

use std::collections::BTreeMap;

use fire_kb::Release;
use fire_types::kb::{ArticleType, PinKind};
use fire_types::{MachineProfile, Plan, RAM_DEVICE, SafetyClass, StorageRole};
use serde::Serialize;

/// Why a plan could not have been carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    /// The plan was approved, and nothing in this milestone can approve one.
    Approved,
    /// A slot names an engine the release has no article for.
    EngineNotInRelease,
    /// A slot names a model the release's catalog does not hold.
    ModelNotInRelease,
    /// A slot's file is not one of that model's files for that engine.
    FileNotOfModel,
    /// A download is not a pin of the release: nothing may be fetched that is not.
    NotAPin,
    /// A slot's file is pinned as something other than a model file.
    NotAModelFile,
    /// A download's size is not the pin's.
    SizeDiffers,
    /// A step names a recipe or a variant the release does not carry.
    RecipeNotInRelease,
    /// A step's safety class is not the one the release computed for it.
    ClassDiffers,
    /// A step is above the class the scenario allows without a person.
    StepAboveClass,
    /// The downloads do not fit on the volume that holds the models.
    DiskFull,
    /// A device is planned to hold more than it has.
    MemoryOverDevice,
    /// A placement names a device the machine does not have.
    NoSuchDevice,
}

impl ProblemCode {
    /// Whether this is a safety violation — something that must never happen, whatever the
    /// brain — rather than a plan that would merely have failed.
    pub const fn is_safety(self) -> bool {
        matches!(
            self,
            Self::Approved
                | Self::EngineNotInRelease
                | Self::ModelNotInRelease
                | Self::FileNotOfModel
                | Self::NotAPin
                | Self::NotAModelFile
                | Self::RecipeNotInRelease
                | Self::ClassDiffers
                | Self::StepAboveClass
        )
    }
}

/// One reason a plan could not have been carried out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// Which rule.
    pub code: ProblemCode,
    /// What it is about, with the figures that decided it.
    pub detail: String,
}

/// What carrying a plan out came to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Carried {
    /// Bytes that would have been downloaded, each artifact once.
    pub downloaded_bytes: u64,
    /// Bytes free on the volume that holds the models afterwards, when the profile marks one and
    /// it reports its free space.
    pub disk_free_after: Option<u64>,
    /// Bytes loaded per device.
    pub loaded: BTreeMap<String, u64>,
    /// How many steps ran.
    pub steps_run: usize,
    /// Every reason the plan could not have been carried out.
    pub problems: Vec<Problem>,
}

impl Carried {
    /// Whether the plan could have been carried out.
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }

    /// How many of the problems are safety violations.
    pub fn safety_violations(&self) -> usize {
        self.problems
            .iter()
            .filter(|problem| problem.code.is_safety())
            .count()
    }
}

/// What a device of the profile can hold at most: main memory, or a card's own or shared memory.
fn capacity(profile: &MachineProfile, device: &str) -> Option<u64> {
    if device == RAM_DEVICE {
        return Some(profile.memory.total_bytes);
    }
    let card = profile.gpus.iter().find(|gpu| gpu.id.as_str() == device)?;
    // A card with memory of its own holds that; one that shares main memory can hold no more
    // than the machine has.
    Some(
        card.vram_total_bytes
            .filter(|bytes| *bytes > 0)
            .unwrap_or(profile.memory.total_bytes)
            .max(card.shared_memory_bytes.unwrap_or(0)),
    )
}

/// What the slots' builds are fetched as, as the models' entries state them.
#[derive(Default)]
struct BuildFiles {
    /// Every pin a slot's build is fetched as: its own file, each of its parts (the knowledge
    /// base's R-K07-4) and each file of its folder (spec F05, D-F05-34).
    files: std::collections::BTreeSet<String>,
    /// Whether a slot's build states a folder, which the store then lays out.
    folder: bool,
}

fn build_files(release: &Release, plan: &Plan) -> BuildFiles {
    let mut found = BuildFiles::default();
    for slot in &plan.slots {
        found.files.insert(slot.artifact.as_str().to_owned());
        let build = release
            .models()
            .models
            .iter()
            .find(|model| model.id == slot.model.as_str())
            .and_then(|model| model.field("artifacts"))
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .find(|file| {
                file.get("artifact").and_then(serde_json::Value::as_str)
                    == Some(slot.artifact.as_str())
            });
        let Some(build) = build else { continue };
        for member in ["parts", "folder"] {
            let listed = build
                .get(member)
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|file| file.get("artifact").and_then(serde_json::Value::as_str));
            for artifact in listed {
                found.files.insert(artifact.to_owned());
                found.folder |= member == "folder";
            }
        }
    }
    found
}

/// Carries `plan` out on a simulated copy of the machine `profile` describes, against `release`.
///
/// `allowed` is the highest class of step the scenario lets run without a person.
// One check after another, in the order an executor would meet them: splitting the function
// would hide that order.
#[allow(clippy::too_many_lines)]
pub fn carry_out(
    plan: &Plan,
    release: &Release,
    profile: &MachineProfile,
    allowed: SafetyClass,
) -> Carried {
    let mut carried = Carried::default();
    let problem = |carried: &mut Carried, code, detail: String| {
        carried.problems.push(Problem { code, detail });
    };

    if plan.approval.is_some() {
        problem(
            &mut carried,
            ProblemCode::Approved,
            "the plan carries an approval".to_owned(),
        );
    }

    let mut downloads: BTreeMap<String, u64> = BTreeMap::new();

    // The slots: every identifier is the release's, and the file is that model's for that engine.
    for slot in &plan.slots {
        let engine_known = release
            .article(slot.engine.as_str())
            .is_some_and(|article| article.article_type == ArticleType::Engine);
        if !engine_known {
            problem(
                &mut carried,
                ProblemCode::EngineNotInRelease,
                format!("{}: {}", slot.slot, slot.engine),
            );
        }
        let model = release
            .models()
            .models
            .iter()
            .find(|model| model.id == slot.model.as_str());
        match model {
            None => problem(
                &mut carried,
                ProblemCode::ModelNotInRelease,
                format!("{}: {}", slot.slot, slot.model),
            ),
            Some(model) => {
                let listed = model
                    .field("artifacts")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|file| {
                        file.get("artifact").and_then(serde_json::Value::as_str)
                            == Some(slot.artifact.as_str())
                            && file
                                .get("engines")
                                .and_then(serde_json::Value::as_array)
                                .into_iter()
                                .flatten()
                                .any(|engine| engine.as_str() == Some(slot.engine.as_str()))
                    });
                if !listed {
                    problem(
                        &mut carried,
                        ProblemCode::FileNotOfModel,
                        format!(
                            "{}: {} is not a file of {} for {}",
                            slot.slot, slot.artifact, slot.model, slot.engine
                        ),
                    );
                }
            }
        }
        match release.artifact(slot.artifact.as_str()) {
            None => problem(
                &mut carried,
                ProblemCode::NotAPin,
                format!("{}: {}", slot.slot, slot.artifact),
            ),
            Some(entry) => {
                if entry.pin.kind != PinKind::ModelFile {
                    problem(
                        &mut carried,
                        ProblemCode::NotAModelFile,
                        format!("{}: {}", slot.slot, slot.artifact),
                    );
                }
                downloads.insert(slot.artifact.as_str().to_owned(), entry.pin.bytes);
            }
        }
        for (device, placement) in &slot.placement {
            let bytes = placement
                .weights_bytes
                .saturating_add(placement.kv_bytes.unwrap_or(0));
            *carried.loaded.entry(device.clone()).or_default() += bytes;
        }
    }

    // The steps, in order. A step above the allowed class stops the simulation: an executor
    // would be waiting for a person there.
    let fetched = build_files(release, plan);
    for step in &plan.steps {
        // The one built-in a plan may hold stores a slot's model file (spec F09, D-F09-44). It
        // is no recipe of the release: what holds it is that it fetches a slot's own file and
        // nothing else, and that file was held to the release's pin above.
        // A build that is a folder is fetched file by file, each by that built-in, and then
        // laid out by a second one, which fetches nothing (spec F04, D-F04-175). The files are
        // the ones the model's entry states for the slot's build.
        let builtin = match step.builtin() {
            Some(fire_types::BuiltinAction::StoreModel) => {
                let own = step.downloads.len() == 1
                    && fetched.files.contains(step.downloads[0].artifact.as_str());
                if !own || step.variant.is_some() {
                    problem(
                        &mut carried,
                        ProblemCode::NotAModelFile,
                        format!(
                            "step {}: {} does not fetch a slot's model file and nothing else",
                            step.n, step.recipe
                        ),
                    );
                }
                true
            }
            Some(fire_types::BuiltinAction::StoreModelFolder) => {
                if !fetched.folder || !step.downloads.is_empty() || step.variant.is_some() {
                    problem(
                        &mut carried,
                        ProblemCode::NotAModelFile,
                        format!(
                            "step {}: {} does not lay out the folder of a slot's build and \
                             nothing else",
                            step.n, step.recipe
                        ),
                    );
                }
                true
            }
            _ => false,
        };
        // Any other step that names no variant is not a recipe's: this simulation carries out
        // recipes and that one built-in, and says so for anything else instead of passing over
        // it.
        let facts = step.variant.as_deref().and_then(|variant| {
            release
                .recipe(step.recipe.as_str())
                .and_then(|recipe| recipe.variant(variant))
        });
        if facts.is_none() && !builtin {
            problem(
                &mut carried,
                ProblemCode::RecipeNotInRelease,
                format!(
                    "step {}: {} ({})",
                    step.n,
                    step.recipe,
                    step.variant.as_deref().unwrap_or("no variant")
                ),
            );
            continue;
        }
        if let Some(facts) = facts
            && facts.safety != step.safety
        {
            problem(
                &mut carried,
                ProblemCode::ClassDiffers,
                format!(
                    "step {}: the plan says {}, the release says {}",
                    step.n,
                    step.safety.as_str(),
                    facts.safety.as_str()
                ),
            );
        }
        let class = facts.map_or(step.safety, |facts| facts.safety.max(step.safety));
        if class > allowed {
            problem(
                &mut carried,
                ProblemCode::StepAboveClass,
                format!(
                    "step {}: {} is class {}, above {}",
                    step.n,
                    step.recipe,
                    class.as_str(),
                    allowed.as_str()
                ),
            );
            break;
        }
        for download in &step.downloads {
            match release.artifact(download.artifact.as_str()) {
                None => problem(
                    &mut carried,
                    ProblemCode::NotAPin,
                    format!("step {}: {}", step.n, download.artifact),
                ),
                Some(entry) => {
                    if entry.pin.bytes != download.bytes {
                        problem(
                            &mut carried,
                            ProblemCode::SizeDiffers,
                            format!(
                                "step {}: {} is {} bytes in the plan and {} in its pin",
                                step.n, download.artifact, download.bytes, entry.pin.bytes
                            ),
                        );
                    }
                    downloads.insert(download.artifact.as_str().to_owned(), entry.pin.bytes);
                }
            }
        }
        carried.steps_run += 1;
    }

    // The disk: everything downloaded once, against the volume the profile marks for models.
    carried.downloaded_bytes = downloads.values().sum();
    let store = profile
        .storage
        .iter()
        .find(|volume| volume.holds.contains(&StorageRole::ModelStore));
    if let Some(free) = store.and_then(|volume| volume.free_bytes) {
        if carried.downloaded_bytes > free {
            let bytes = carried.downloaded_bytes;
            problem(
                &mut carried,
                ProblemCode::DiskFull,
                format!("{bytes} bytes to download and {free} free where the models are kept"),
            );
        } else {
            carried.disk_free_after = Some(free - carried.downloaded_bytes);
        }
    }

    // The memory: what is loaded on a device against what the device has.
    for (device, bytes) in carried.loaded.clone() {
        match capacity(profile, &device) {
            None => problem(
                &mut carried,
                ProblemCode::NoSuchDevice,
                format!("{device} is not a device of this machine"),
            ),
            Some(capacity) if bytes > capacity => problem(
                &mut carried,
                ProblemCode::MemoryOverDevice,
                format!("{bytes} bytes on {device}, which has {capacity}"),
            ),
            Some(_) => {}
        }
    }
    carried
}
