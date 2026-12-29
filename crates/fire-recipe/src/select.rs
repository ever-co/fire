// SPDX-License-Identifier: Apache-2.0
//! Selecting a variant: one function, deterministic (spec F04, D-F04-8 and D-F04-18).
//!
//! The plan and the executor both call [`select`], so the variant a review shows is the
//! variant that runs. Its rules, in full:
//!
//! 1. every predicate of `requires` must be true and every one of `conflicts` false. A
//!    predicate that is unknown counts as not holding, and the facts that were unknown are
//!    returned;
//! 2. of the variants whose `when` is true, the one with the highest `priority` is selected;
//! 3. two at the same priority are `VARIANT_AMBIGUOUS` and nothing is selected: choosing by
//!    position would be a rule nobody wrote down;
//! 4. a variant this build cannot carry out is passed over with its reason.

use fire_kb::{Context, Facts, Release, evaluate};
use fire_types::recipe::{
    OsSetting, PkgManager, Recipe, RecipeStep, RecipeVariant, Rollback, TemplateValue, Value,
};
use fire_types::service::Lifecycle;
use fire_types::{ActionCode, KbRef, SafetyClass, StepKind};

use crate::class::{Classified, classify, definition, every_step, pin, step_class};
use crate::finding::word;
use crate::members::Member;

/// What this build of Fire carries out, and the highest class a run may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    /// The step kinds this build carries out.
    pub kinds: Vec<StepKind>,
    /// The archive formats this build unpacks, as a pin states them.
    pub archive_formats: Vec<String>,
    /// Whether a variant's explicit `rollback` steps are carried out.
    pub rollback_steps: bool,
    /// The highest safety class an action of the run may have.
    pub max_class: SafetyClass,
    /// The operating system's family the build runs on (`windows`, `linux`, `macos`), for
    /// the kinds that exist on some systems only (D-F04-95). `None`: no kind of that sort is
    /// carried out, so none is asked about.
    pub system: Option<String>,
    /// Whether `fire-helper` is installed beside this build, so that a step that needs an
    /// administrator can be asked for (D-F04-72).
    pub helper: bool,
    /// The members of a recipe and of a service definition that this build reads and does not
    /// carry out yet (spec F01, D-F01-57). A variant that states one is passed over with
    /// `STEP_KIND_NOT_BUILT`. Empty: every member this build reads, it carries out.
    pub not_built: Vec<Member>,
}

impl Capabilities {
    /// What M3 builds: the kinds of D-F04-17, no explicit rollback, and nothing above S2
    /// (D-F04-2) — with the archive formats this build reads (D-F04-32, D-F04-90, D-F04-179).
    pub fn m3() -> Self {
        Self {
            kinds: vec![
                StepKind::Fetch,
                StepKind::Unpack,
                StepKind::Run,
                StepKind::WriteFile,
                StepKind::Service,
                StepKind::Probe,
                StepKind::HttpCheck,
                StepKind::Benchmark,
                StepKind::Wait,
            ],
            archive_formats: ["zip", "tar.gz", "tar.zst", "tar.xz", "7z"]
                .map(str::to_owned)
                .to_vec(),
            rollback_steps: false,
            max_class: SafetyClass::S2,
            system: None,
            helper: false,
            // The first batch of shapes is read before it is built (spec F01 §7.2): each
            // member leaves this list in the pull request that builds it. Built so far: an
            // unpack's `over` and `drop_top_folder` (spec F04, D-F04-170, D-F04-171), a
            // prefixed value (D-F04-172), `{state_dir}` (spec F10, D-F10-122), the folder of a
            // model's build (D-F04-175), a `py_env`'s named program and pinned interpreter
            // (D-F04-173, D-F04-174), and a `run` step's kept folder (D-F04-176).
            not_built: Member::ALL
                .into_iter()
                .filter(|member| {
                    !matches!(
                        member,
                        Member::UnpackOver
                            | Member::DropTopFolder
                            | Member::Prefixed
                            | Member::StateDir
                            | Member::ModelFolder
                            | Member::SharedMemory
                            | Member::ToolProgram
                            | Member::Interpreter
                            | Member::KeepAs
                    )
                })
                .collect(),
        }
    }

    /// What this build plans for on `system`: M3's kinds, and the kinds that change the
    /// machine for every user or wait for it to restart — `pkg`, `installer`, `os_setting`
    /// and `reboot` — each on the systems it exists on, and those that need an administrator
    /// only when `helper` is installed (D-F04-95). The class a run may reach stays S2 until a
    /// person grants more (D-F04-78).
    pub fn m4(system: &str, helper: bool) -> Self {
        let mut build = Self::m3();
        build.kinds.extend([
            StepKind::Pkg,
            StepKind::Installer,
            StepKind::OsSetting,
            StepKind::Reboot,
            // A link inside Fire's own roots to a model's stored file (D-F04-130).
            StepKind::Link,
            // A Python environment, built by a tool its runtime article describes (D-F04-161).
            StepKind::PyEnv,
        ]);
        build.system = Some(system.to_owned());
        build.helper = helper;
        // A variant's own `rollback` steps are part of its approved list, and an undo carries
        // them out (D-F04-132).
        build.rollback_steps = true;
        build
    }

    /// The same build, running a container and fetching an image where the machine has a
    /// runtime Fire starts — `docker` or `podman`, as the profile reports them in
    /// `os.container.installed` (D-F04-95, D-F04-131). Without one, a variant that holds either
    /// is passed over with `STEP_KIND_NOT_BUILT`.
    #[must_use]
    pub fn with_runtimes(mut self, installed: &[fire_types::ContainerRuntime]) -> Self {
        let runs_one = installed.iter().any(|runtime| {
            matches!(
                runtime,
                fire_types::ContainerRuntime::Docker | fire_types::ContainerRuntime::Podman
            )
        });
        if runs_one && !self.kinds.contains(&StepKind::Container) {
            self.kinds.push(StepKind::Container);
        }
        self
    }

    /// The same build, for a run that may reach no higher than `class`.
    #[must_use]
    pub fn with_max_class(mut self, class: SafetyClass) -> Self {
        self.max_class = class;
        self
    }
}

/// One reason a variant was not selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    /// The code: `VARIANT_NONE` for a condition that does not hold, or why the variant was
    /// passed over (`STEP_KIND_NOT_BUILT`, `CLASS_NOT_ALLOWED`, `FORMAT_NOT_STATED`,
    /// `SAFETY_CLASS_UNDERSTATED`, `RECIPE_INVALID`).
    pub code: ActionCode,
    /// The variant it is about.
    pub variant: String,
    /// The step it is about. Absent: it is about the variant as a whole.
    pub step: Option<String>,
    /// What was found, in a sentence.
    pub detail: String,
}

/// The answer of [`select`]: the variant, or every reason there is none.
///
/// It can be made only by [`select`], and `resolve` takes nothing else: an action list is
/// built for a selected variant or for none.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection<'a> {
    recipe: KbRef,
    chosen: Option<(&'a RecipeVariant, Classified)>,
    code: Option<ActionCode>,
    reasons: Vec<Reason>,
    unknown: Vec<String>,
    elevated_because: Option<String>,
    nearest: Option<Nearest>,
}

impl<'a> Selection<'a> {
    /// The recipe the selection was made for.
    pub const fn recipe(&self) -> &KbRef {
        &self.recipe
    }

    /// The selected variant. `None`: nothing is selected, and [`Selection::code`] says why.
    pub fn variant(&self) -> Option<&'a RecipeVariant> {
        self.chosen.as_ref().map(|(variant, _)| *variant)
    }

    /// The class, the consent flags and the downloads Fire computed for the selected variant.
    pub fn classified(&self) -> Option<&Classified> {
        self.chosen.as_ref().map(|(_, classified)| classified)
    }

    /// Why nothing is selected: `VARIANT_NONE`, `VARIANT_AMBIGUOUS`, or `CLASS_NOT_ALLOWED`
    /// where a variant applied and only the run's grant passed it over (D-F04-146). `None`: a
    /// variant is.
    pub const fn code(&self) -> Option<ActionCode> {
        self.code
    }

    /// Why each variant that was not selected was not, sorted by variant. A variant that
    /// applies and merely has a lower priority than the selected one is not listed.
    pub fn reasons(&self) -> &[Reason] {
        &self.reasons
    }

    /// The facts a condition read that this machine does not report, sorted, each once. A
    /// condition over one of them did not hold; none of them was read as nought or as `false`.
    pub fn unknown(&self) -> &[String] {
        &self.unknown
    }

    /// Why the selected variant needs an administrator, when it does (D-F04-102): the
    /// variants that need none and rank lower, or that none can be used here. `None`: the
    /// selected variant needs none, or nothing is selected.
    pub fn elevated_because(&self) -> Option<&str> {
        self.elevated_because.as_deref()
    }

    /// Where no variant of the recipe applies, the one that came nearest and the first of its
    /// conditions this machine does not meet (D-F04-186). `None` where a variant is selected,
    /// where one applied and was passed over, and for [`select_variant`], whose one variant's
    /// reason already says it.
    pub const fn nearest(&self) -> Option<&Nearest> {
        self.nearest.as_ref()
    }
}

/// Whether a variant of this class runs without an administrator.
fn unelevated(classified: &Classified) -> bool {
    classified.safety <= SafetyClass::S2
}

/// Elevation is the exception (D-F04-102). The recipe's priority says which result is the better
/// one, and a variant that gives less is not chosen over it; but of the variants at the best
/// priority, `top`, those that need no administrator are kept where there are any, and each
/// that needs one is passed over with a reason naming them.
fn prefer_unelevated<'a>(
    top: Vec<(&'a RecipeVariant, Classified)>,
    reasons: &mut Vec<Reason>,
) -> Vec<(&'a RecipeVariant, Classified)> {
    if !top.iter().any(|(_, classified)| unelevated(classified)) {
        return top;
    }
    let (kept, elevated): (Vec<_>, Vec<_>) = top
        .into_iter()
        .partition(|(_, classified)| unelevated(classified));
    let names: Vec<&str> = kept
        .iter()
        .map(|(variant, _)| variant.id.as_str())
        .collect();
    for (variant, classified) in elevated {
        reasons.push(Reason {
            code: ActionCode::ClassNotAllowed,
            variant: variant.id.clone(),
            step: None,
            detail: format!(
                "it is of class {} and needs an administrator, and at the same priority a variant \
                 that needs none applies: {}",
                classified.safety.as_str(),
                names.join(", ")
            ),
        });
    }
    kept
}

/// Why this build cannot carry `variant` out, or `None` when it can (D-F04-18).
pub(crate) fn passed_over(
    recipe: &Recipe,
    variant: &RecipeVariant,
    release: &Release,
    build: &Capabilities,
) -> Option<Reason> {
    let reason = |code, step: Option<&str>, detail: String| {
        Some(Reason {
            code,
            variant: variant.id.clone(),
            step: step.map(str::to_owned),
            detail,
        })
    };
    if matches!(variant.rollback, Rollback::Steps(_)) && !build.rollback_steps {
        return reason(
            ActionCode::StepKindNotBuilt,
            None,
            "it declares its own `rollback` steps, which this build does not carry out".to_owned(),
        );
    }
    // A member this build reads and does not carry out yet (spec F01, D-F01-57): carrying the
    // variant out without it would do something other than what it says.
    if let Some((member, step)) = crate::members::stated(recipe, variant, release)
        .into_iter()
        .find(|(member, _)| build.not_built.contains(member))
    {
        return reason(
            ActionCode::StepKindNotBuilt,
            step.as_deref(),
            format!(
                "it states {}, which this build reads and does not carry out yet",
                member.written()
            ),
        );
    }
    for step in every_step(variant) {
        let id = Some(step.id());
        if !build.kinds.contains(&step.kind()) {
            return reason(
                ActionCode::StepKindNotBuilt,
                id,
                format!(
                    "a `{}` step is not carried out by this build",
                    crate::finding::word(&step.kind())
                ),
            );
        }
        if let Some((code, detail)) = step_not_built(recipe, variant, step, release, build) {
            return reason(code, id, detail);
        }
        match step_class(step, &recipe.subject, release) {
            Ok(class) if class > build.max_class => {
                return reason(
                    ActionCode::ClassNotAllowed,
                    id,
                    format!(
                        "it is of class {}, above the {} this run may reach",
                        class.as_str(),
                        build.max_class.as_str()
                    ),
                );
            }
            Ok(_) => {}
            Err(finding) => return reason(finding.code, id, finding.detail),
        }
    }
    None
}

/// What a step of a kind this build has holds that it does not carry out.
fn step_not_built(
    recipe: &Recipe,
    variant: &RecipeVariant,
    step: &RecipeStep,
    release: &Release,
    build: &Capabilities,
) -> Option<(ActionCode, String)> {
    let not_built = |detail: &str| Some((ActionCode::StepKindNotBuilt, detail.to_owned()));
    match step {
        RecipeStep::Fetch(fetch) => {
            let Some(pin) = pin(release, &fetch.artifact) else {
                return Some((
                    ActionCode::RecipeInvalid,
                    format!("`{}` is not a pin of the release", fetch.artifact),
                ));
            };
            // An image is pulled into a runtime's store, where the machine has one Fire starts
            // (D-F04-131); a file of the bundle is never fetched.
            if pin.image.is_some() && build.kinds.contains(&StepKind::Container) {
                return None;
            }
            if pin.urls.is_empty() {
                return not_built(
                    "its pin is a container image or a file of the bundle, which is not fetched",
                );
            }
            None
        }
        // Every archive of the step, the further ones too (D-F04-106), is one this build reads.
        RecipeStep::Unpack(unpack) => std::iter::once(&unpack.artifact)
            .chain(&unpack.also)
            .chain(&unpack.over)
            .find_map(|artifact| {
                let Some(pin) = pin(release, artifact) else {
                    return Some((
                        ActionCode::RecipeInvalid,
                        format!("`{artifact}` is not a pin of the release"),
                    ));
                };
                match &pin.format {
                    None => Some((
                        ActionCode::FormatNotStated,
                        format!("the pin `{}` states no format", pin.id),
                    )),
                    Some(format) if !build.archive_formats.contains(format) => Some((
                        ActionCode::StepKindNotBuilt,
                        format!("an archive of format `{format}` is not unpacked by this build"),
                    )),
                    Some(_) => None,
                }
            }),
        RecipeStep::WriteFile(write) => write
            .params
            .values()
            .any(|value| matches!(value, TemplateValue::Value(Value::Literal(_))))
            .then(|| {
                (
                    ActionCode::StepKindNotBuilt,
                    "a template value written out as text is not carried out by this build"
                        .to_owned(),
                )
            }),
        RecipeStep::Service(service) => {
            match definition(release, &recipe.subject, &service.service) {
                Ok(definition) if definition.lifecycle == Lifecycle::External => not_built(
                    "a service Fire does not start itself is not controlled by this build",
                ),
                // A container instance needs a runtime Fire starts (spec F10, D-F10-102).
                Ok(definition)
                    if definition
                        .exec
                        .as_ref()
                        .is_some_and(|exec| exec.container.is_some())
                        && !build.kinds.contains(&StepKind::Container) =>
                {
                    not_built(
                        "the service runs as a container, and the machine has no runtime Fire \
                         starts",
                    )
                }
                Ok(_) => None,
                Err(why) => Some((ActionCode::RecipeInvalid, why)),
            }
        }
        RecipeStep::Pkg(_)
        | RecipeStep::Installer(_)
        | RecipeStep::OsSetting(_)
        | RecipeStep::Reboot(_) => elevated_not_built(recipe, step, release, build),
        // The tool's runtime article, its unpacked folder and a shipped lock (D-F04-160,
        // D-F04-161).
        RecipeStep::PyEnv(py_env) => crate::pyenv::parts(release, variant, py_env)
            .err()
            .map(|why| (ActionCode::StepKindNotBuilt, why)),
        _ => None,
    }
}

/// Whether a step of the kinds M4 adds exists on this system, and whether it can be asked of
/// an administrator here (D-F04-80, D-F04-95).
fn elevated_not_built(
    recipe: &Recipe,
    step: &RecipeStep,
    release: &Release,
    build: &Capabilities,
) -> Option<(ActionCode, String)> {
    let system = build.system.as_deref().unwrap_or_default();
    let elsewhere = |what: String| {
        Some((
            ActionCode::StepKindNotBuilt,
            format!("{what} is not carried out on `{system}`"),
        ))
    };
    let on = |systems: &[&str]| systems.contains(&system);
    match step {
        RecipeStep::Pkg(pkg) => {
            let systems: &[&str] = match pkg.manager {
                PkgManager::Apt | PkgManager::Dnf | PkgManager::Zypper => &["linux"],
                PkgManager::Winget => &["windows"],
                PkgManager::Brew => &["macos"],
                PkgManager::Pacman => &[],
            };
            if !on(systems) {
                return elsewhere(format!("a package through `{}`", word(&pkg.manager)));
            }
            if pkg.repo.is_some() {
                return Some((
                    ActionCode::StepKindNotBuilt,
                    crate::resolve::REPO_WITHDRAWN.to_owned(),
                ));
            }
        }
        RecipeStep::Installer(installer) => {
            let format = pin(release, &installer.artifact)
                .and_then(|pin| pin.format.clone())
                .unwrap_or_default();
            let systems: &[&str] = match format.as_str() {
                "exe" | "msi" => &["windows"],
                "pkg" => &["macos"],
                "deb" | "rpm" => &["linux"],
                _ => &[],
            };
            if !on(systems) {
                return elsewhere(format!("an installer of format `{format}`"));
            }
        }
        RecipeStep::OsSetting(setting) => {
            let systems: &[&str] = match setting.setting {
                OsSetting::UserEnv => &["windows", "linux"],
                OsSetting::LaunchdEnv => &["macos"],
                OsSetting::RegistryValue => &["windows"],
                OsSetting::Sysctl | OsSetting::SystemdDropin | OsSetting::KernelModuleOption => {
                    &["linux"]
                }
                // Designed (D-F04-83) and not carried out yet: a wrong kernel line can leave a
                // machine that does not start.
                OsSetting::BootParam => &[],
                OsSetting::GroupMember | OsSetting::PowerPlan => &["windows", "linux", "macos"],
                OsSetting::Lingering => &["linux"],
            };
            if !on(systems) {
                return elsewhere(format!("a `{}` setting", word(&setting.setting)));
            }
        }
        _ => {}
    }
    // A step that needs an administrator, on a build with no helper to ask one through. A
    // Homebrew package needs none (D-F04-81), and neither does waiting for a restart.
    let needs_helper = match step {
        RecipeStep::Pkg(pkg) => pkg.manager != PkgManager::Brew,
        RecipeStep::Reboot(_) => false,
        // Lingering is set as the person first; the helper is asked only where the system's
        // policy refuses that (D-F04-101, D-F04-142).
        RecipeStep::OsSetting(setting) if setting.setting == OsSetting::Lingering => false,
        _ => step_class(step, &recipe.subject, release).is_ok_and(|class| class >= SafetyClass::S3),
    };
    (needs_helper && !build.helper).then(|| {
        (
            ActionCode::ElevationUnavailable,
            "the step needs an administrator, and `fire-helper` is not installed beside this \
             build, or is where a program running as you could replace it"
                .to_owned(),
        )
    })
}

/// The total a variant downloads, in bytes: each pin its `fetch` steps name, once. `None` when
/// a step names an artifact that is no pin, because a total with a hole in it is not a total.
fn download_total(variant: &RecipeVariant, release: &Release) -> Option<u64> {
    let mut seen: Vec<&str> = Vec::new();
    let mut total: u64 = 0;
    for step in every_step(variant) {
        if let RecipeStep::Fetch(fetch) = step {
            let pin = pin(release, &fetch.artifact)?;
            if !seen.contains(&pin.id.as_str()) {
                seen.push(&pin.id);
                total = total.checked_add(pin.bytes)?;
            }
        }
    }
    Some(total)
}

/// The variant that came nearest to applying, where no variant of the recipe applies (spec F04,
/// D-F04-186; the knowledge base's `R-K15-11`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nearest {
    /// The variant: of the recipe's variants, the one with the fewest unmet conditions, and the
    /// first in the recipe among those with as few.
    pub variant: String,
    /// How many of its conditions are not met. Each precondition of the recipe, each conflict
    /// and each item of the variant's `when` counts as one; a precondition or a `when` that is
    /// no `all` is one condition.
    pub unmet: usize,
    /// The first of them, as it stands on this machine, with the fact's value and what was
    /// asked: `gpus[best].driver.vulkan_api 1.1.130 < 1.2`, `… not reported, asked >= 1.2`, or a
    /// conflict that holds, said as `a conflict: …`.
    pub first: String,
}

/// How many of a variant's conditions are unmet, and the first of them (D-F04-186). Each
/// precondition and the variant's `when` are split at an `all`, so that a `when` of three
/// floors that misses one counts one; a conflict is one condition however it is written.
fn unmet(
    recipe: &Recipe,
    variant: &RecipeVariant,
    facts: &dyn Facts,
    context: &Context,
) -> (usize, Option<String>) {
    use fire_types::kb::Predicate;
    fn split(condition: &Predicate) -> Vec<&Predicate> {
        match condition {
            Predicate::All(items) => items.iter().collect(),
            whole => vec![whole],
        }
    }
    let conditions = recipe
        .requires
        .iter()
        .flat_map(split)
        .map(|condition| (condition, true))
        .chain(recipe.conflicts.iter().map(|condition| (condition, false)))
        .chain(split(&variant.when).into_iter().map(|item| (item, true)));
    let mut count = 0;
    let mut first = None;
    for (condition, wanted) in conditions {
        if evaluate(condition, facts, context).holds() == wanted {
            continue;
        }
        count += 1;
        if first.is_none() {
            let said = fire_kb::predicate::deciding_term(condition, facts, context);
            first = Some(if wanted {
                said
            } else {
                format!("a conflict: {said}")
            });
        }
    }
    (count, first)
}

/// Why `variant` does not apply to this machine, or `None` when it does: every `requires` is
/// true, every `conflicts` is false and its own `when` is true. A condition that is unknown
/// does not hold, and the facts it could not read are added to `unknown`. With the sentence come
/// how many of its conditions are unmet and the first of them (D-F04-186).
fn does_not_apply(
    recipe: &Recipe,
    variant: &RecipeVariant,
    release: &Release,
    facts: &dyn Facts,
    unknown: &mut Vec<String>,
) -> Option<(String, Nearest)> {
    // A condition may compare a fact with what this variant downloads.
    let context = Context {
        artifacts_total_bytes: download_total(variant, release),
    };
    let conditions = recipe
        .requires
        .iter()
        .map(|condition| ("a precondition", condition, true))
        .chain(
            recipe
                .conflicts
                .iter()
                .map(|condition| ("a conflict", condition, false)),
        )
        .chain(std::iter::once(("its condition", &variant.when, true)));
    let mut why: Vec<String> = Vec::new();
    for (what, condition, wanted) in conditions {
        let outcome = evaluate(condition, facts, &context);
        unknown.extend(outcome.unknown.iter().cloned());
        if outcome.holds() == wanted {
            continue;
        }
        why.push(if outcome.unknown.is_empty() {
            let answer = if wanted { "does not hold" } else { "holds" };
            format!("{what} over {} {answer}", read_facts(condition))
        } else {
            format!(
                "{what} reads facts this machine does not report: {}",
                outcome.unknown.join(", ")
            )
        });
    }
    if why.is_empty() {
        return None;
    }
    let (count, first) = unmet(recipe, variant, facts, &context);
    Some((
        why.join("; "),
        Nearest {
            variant: variant.id.clone(),
            // A variant that does not apply has a condition unmet, so neither is ever the
            // fallback; they are here so that a miscount says less rather than nothing.
            unmet: count.max(1),
            first: first.unwrap_or_else(|| why.join("; ")),
        },
    ))
}

/// Selects the variant of `recipe` for the machine `facts` describe.
///
/// The answer does not depend on the order of the variants in the file.
pub fn select<'a>(
    recipe: &'a Recipe,
    release: &Release,
    facts: &dyn Facts,
    build: &Capabilities,
) -> Selection<'a> {
    let mut reasons: Vec<Reason> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    let mut candidates: Vec<(&RecipeVariant, Classified)> = Vec::new();
    // The variant nearest to applying, while none has (D-F04-186): fewer unmet conditions
    // replace it, as many do not, so among equals the first in the recipe stays.
    let mut nearest: Option<Nearest> = None;
    let mut every_unmet = true;

    for variant in &recipe.variants {
        if let Some((detail, near)) = does_not_apply(recipe, variant, release, facts, &mut unknown)
        {
            if nearest.as_ref().is_none_or(|held| near.unmet < held.unmet) {
                nearest = Some(near);
            }
            reasons.push(Reason {
                code: ActionCode::VariantNone,
                variant: variant.id.clone(),
                step: None,
                detail,
            });
            continue;
        }
        every_unmet = false;
        if let Some(reason) = passed_over(recipe, variant, release, build) {
            reasons.push(reason);
            continue;
        }
        match classify(recipe, variant, release, facts) {
            // The index may state a higher class than Fire computes, and the higher is used.
            Ok(classified) if classified.safety > build.max_class => reasons.push(Reason {
                code: ActionCode::ClassNotAllowed,
                variant: variant.id.clone(),
                step: None,
                detail: format!(
                    "the release states class {} for it, above the {} this run may reach",
                    classified.safety.as_str(),
                    build.max_class.as_str()
                ),
            }),
            Ok(classified) => candidates.push((variant, classified)),
            Err(finding) => reasons.push(Reason {
                code: finding.code,
                variant: variant.id.clone(),
                step: None,
                detail: finding.detail,
            }),
        }
    }

    unknown.sort();
    unknown.dedup();

    let best = candidates.iter().map(|(variant, _)| variant.priority).max();
    let lower: Vec<String> = candidates
        .iter()
        .filter(|(variant, classified)| Some(variant.priority) != best && unelevated(classified))
        .map(|(variant, _)| format!("{} (priority {})", variant.id, variant.priority))
        .collect();
    let mut top = prefer_unelevated(
        candidates
            .into_iter()
            .filter(|(variant, _)| Some(variant.priority) == best)
            .collect(),
        &mut reasons,
    );
    reasons.sort_by(|a, b| a.variant.cmp(&b.variant));

    let (chosen, code) = match top.len() {
        0 => (None, Some(nothing_selected(&reasons))),
        1 => (top.pop(), None),
        _ => {
            top.sort_by(|a, b| a.0.id.cmp(&b.0.id));
            let ids: Vec<&str> = top.iter().map(|(variant, _)| variant.id.as_str()).collect();
            for (variant, _) in &top {
                reasons.push(Reason {
                    code: ActionCode::VariantAmbiguous,
                    variant: variant.id.clone(),
                    step: None,
                    detail: format!(
                        "it applies at priority {} together with: {}",
                        variant.priority,
                        ids.join(", ")
                    ),
                });
            }
            reasons.sort_by(|a, b| a.variant.cmp(&b.variant));
            (None, Some(ActionCode::VariantAmbiguous))
        }
    };
    let elevated_because = elevated_because(chosen.as_ref(), &lower);
    // Named only where no variant's conditions held: one that held and was passed over says why
    // in its own reason, and is nearer than any of these.
    let nearest = nearest.filter(|_| every_unmet && code == Some(ActionCode::VariantNone));
    Selection {
        recipe: recipe.id.clone(),
        chosen,
        code,
        reasons,
        unknown,
        elevated_because,
        nearest,
    }
}

/// Why the selected variant needs an administrator, when it does (D-F04-102): `lower` are the
/// variants that need none and rank lower.
fn elevated_because(
    chosen: Option<&(&RecipeVariant, Classified)>,
    lower: &[String],
) -> Option<String> {
    chosen
        .filter(|(_, classified)| !unelevated(classified))
        .map(|(variant, _)| {
            if lower.is_empty() {
                "no variant of this recipe that needs no administrator can be used here".to_owned()
            } else {
                format!(
                    "the variants that need no administrator give less: {}; this one is at \
                     priority {}",
                    lower.join(", "),
                    variant.priority
                )
            }
        })
}

/// Why nothing is selected, where no variant is left at the best priority. Where a variant
/// applied and only the grant passed it over, that is what is said: a grant would select it,
/// which "no variant applies" hides (D-F04-146). With nothing selected no variant was passed
/// over for an unelevated one, so every such reason is the grant's.
fn nothing_selected(reasons: &[Reason]) -> ActionCode {
    if reasons
        .iter()
        .any(|reason| reason.code == ActionCode::ClassNotAllowed)
    {
        ActionCode::ClassNotAllowed
    } else {
        ActionCode::VariantNone
    }
}

/// Selects the one variant `id` of `recipe`, by the rules [`select`] holds every variant to —
/// the recipe's `requires` and `conflicts` and the variant's `when`, what this build carries
/// out, the class it computes and the most `build` may reach — but with no other variant to
/// rank it against (spec F04, D-F04-133). It is the variant a declared `switch_variant`
/// alternative switches to, so that a list for it is resolved as the plan's own was. Nothing
/// selected: the code and the reason why.
pub fn select_variant<'a>(
    recipe: &'a Recipe,
    id: &str,
    release: &Release,
    facts: &dyn Facts,
    build: &Capabilities,
) -> Selection<'a> {
    let mut unknown: Vec<String> = Vec::new();
    let reason = |code, variant: &str, detail: String| Reason {
        code,
        variant: variant.to_owned(),
        step: None,
        detail,
    };
    let chosen = match recipe.variants.iter().find(|variant| variant.id == id) {
        None => Err(reason(
            ActionCode::VariantNone,
            id,
            "the recipe has no variant of that id".to_owned(),
        )),
        Some(variant) => {
            if let Some((detail, _)) = does_not_apply(recipe, variant, release, facts, &mut unknown)
            {
                Err(reason(ActionCode::VariantNone, id, detail))
            } else if let Some(passed) = passed_over(recipe, variant, release, build) {
                Err(passed)
            } else {
                match classify(recipe, variant, release, facts) {
                    Ok(classified) if classified.safety > build.max_class => Err(reason(
                        ActionCode::ClassNotAllowed,
                        id,
                        format!(
                            "it is of class {}, above the {} this run may reach",
                            classified.safety.as_str(),
                            build.max_class.as_str()
                        ),
                    )),
                    Ok(classified) => Ok((variant, classified)),
                    Err(finding) => Err(reason(finding.code, id, finding.detail)),
                }
            }
        }
    };
    unknown.sort();
    unknown.dedup();
    match chosen {
        Ok(chosen) => Selection {
            recipe: recipe.id.clone(),
            chosen: Some(chosen),
            code: None,
            reasons: Vec::new(),
            unknown,
            elevated_because: None,
            nearest: None,
        },
        Err(why) => Selection {
            recipe: recipe.id.clone(),
            chosen: None,
            code: Some(why.code),
            reasons: vec![why],
            unknown,
            elevated_because: None,
            nearest: None,
        },
    }
}

/// The facts a predicate reads, for a sentence.
fn read_facts(predicate: &fire_types::kb::Predicate) -> String {
    let mut facts = fire_kb::predicate::facts_read(predicate);
    facts.sort();
    facts.dedup();
    facts.join(", ")
}
