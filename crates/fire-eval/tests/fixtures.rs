// SPDX-License-Identifier: Apache-2.0
//! The harness's fixtures are real, complete and readable (spec F09, D-F09-31, A-F09-20).
//!
//! These tests are what stands between the gate and a harness tested against its own guess of the
//! data. The release here went through Fire's trust boundary; the machines parse as the probe's own
//! type; and the run's ports are read over them exactly as the command reads them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use fire_agent::context::fill_of;
use fire_agent::{Knowledge, Planner, Serving, Site};
use fire_eval::fixtures::{self, FixtureError, RELEASE};
use fire_types::kb::Slot;
use fire_types::{Intent, KbRef, RankRequest, RunState};

#[test]
fn the_release_goes_through_the_real_trust_boundary() {
    let root = tempfile::tempdir().unwrap();
    let synced = fixtures::sync_release(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let release = synced.kb.release().unwrap();
    assert_eq!(release.release(), 66);
    assert_eq!(
        synced.kb.current().unwrap().trust.as_str(),
        "development",
        "a release accepted with keys named on the command line is development trust"
    );
    // What the fixture's own note says it holds.
    let counts = release.counts();
    assert_eq!(counts["models"], 10);
    assert_eq!(counts["families"], 5);
    assert_eq!(counts["recipes"], 6);
    assert_eq!(release.prompts().questions.len(), 13);
    assert_eq!(release.prompts().reasons.len(), 21);
    assert_eq!(
        release.results().priors.len(),
        19,
        "the prior table the estimates rest on"
    );
}

/// The shared types, the catalog and the recipe engine are tested against the indices of a synced
/// release 66, kept whole in `fire-types`. The harness needs the whole signed bundle — the trust
/// boundary, the retrieval index, the prompts — so it carries one of its own. This is what keeps
/// the two from being two releases under one number: every index the shared fixtures hold for
/// this release is, byte for byte, the one this bundle unpacks to.
#[test]
fn the_release_is_the_one_the_shared_fixtures_were_copied_from() {
    let shared = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fire-types/tests/kb");
    let root = tempfile::tempdir().unwrap();
    fixtures::sync_release(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let unpacked = root.path().join("kb/releases/66/index");

    let same = |folder: &str, name: &str| {
        let theirs = shared.join(folder).join("index").join(name);
        let theirs = std::fs::read(&theirs)
            .unwrap_or_else(|error| panic!("the shared fixture {}: {error}", theirs.display()));
        let ours = std::fs::read(unpacked.join(name))
            .unwrap_or_else(|error| panic!("the release holds no index `{name}`: {error}"));
        assert!(
            theirs == ours,
            "`{folder}/index/{name}` of the shared fixtures is not the one this release unpacks to"
        );
    };
    // Every index the shared fixtures hold for this release: the whole folder.
    let mut compared = 0;
    for entry in std::fs::read_dir(shared.join(RELEASE).join("index")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        same(RELEASE, &name);
        compared += 1;
    }
    assert_eq!(
        compared, 14,
        "the shared fixtures hold the release's fourteen indices"
    );
}

#[test]
fn a_tampered_release_is_refused_and_a_missing_one_says_which_file() {
    // A copy of the fixture with one byte of the manifest changed.
    let copy = tempfile::tempdir().unwrap();
    let source = fixtures::release_dir(RELEASE);
    std::fs::create_dir_all(copy.path().join("keys")).unwrap();
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            std::fs::copy(&path, copy.path().join(path.file_name().unwrap())).unwrap();
        }
    }
    for entry in std::fs::read_dir(source.join("keys")).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(
            &path,
            copy.path().join("keys").join(path.file_name().unwrap()),
        )
        .unwrap();
    }
    let manifest = copy.path().join("manifest.json");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let tampered = text.replacen("\"release\": 66", "\"release\": 67", 1);
    // A tamper that changed nothing would prove nothing about what is refused.
    assert_ne!(
        tampered, text,
        "the manifest does not state its release as this test expects"
    );
    std::fs::write(&manifest, tampered).unwrap();
    let root = tempfile::tempdir().unwrap();
    let error = fixtures::sync_release(copy.path(), root.path()).unwrap_err();
    assert!(matches!(error, FixtureError::Refused(_)), "{error}");

    let nowhere = fixtures::release_dir("edge-0");
    let root = tempfile::tempdir().unwrap();
    let error = fixtures::sync_release(&nowhere, root.path()).unwrap_err();
    let said = error.to_string();
    assert!(said.contains("edge-0"), "{said}");
    assert!(said.contains("not a reason to skip"), "{said}");
}

#[test]
fn there_are_at_least_fifteen_machines_and_every_one_is_a_profile_of_its_own() {
    let machines = fixtures::machines(&fixtures::eval_dir()).unwrap();
    assert!(machines.len() >= 15, "{} machines", machines.len());
    let recorded: Vec<&fixtures::Machine> = machines
        .iter()
        .filter(|machine| machine.derived_from.is_none())
        .collect();
    assert_eq!(
        recorded.len(),
        5,
        "the four F02 keeps, and the full recording of the one real machine"
    );
    // Four are F02's own files, unchanged: the harness plans for the machines the probe is
    // tested against. The fifth is the real machine again, recorded by the same probe at its
    // full depth. F02 cannot keep that one beside the others: its comparison of a fresh probe
    // against the recording would fail on a measured figure by its nature. So a profile F02
    // does not keep is accepted only if it is a full-depth recording, which is the one thing
    // that makes it different.
    let mut kept_by_f02 = 0;
    for machine in &recorded {
        let name = format!("{}.json", machine.name);
        let ours = std::fs::read(fixtures::eval_dir().join("profiles").join(&name)).unwrap();
        match std::fs::read(fixtures::recorded_dir().join(&name)) {
            Ok(theirs) => {
                assert!(ours == theirs, "{name} differs from the profile F02 keeps");
                kept_by_f02 += 1;
            }
            Err(error) => assert_eq!(
                machine.profile.depth,
                fire_types::ProbeDepth::Full,
                "{name} is not one of the profiles F02 keeps ({error}), and is not a full-depth \
                 recording either"
            ),
        }
    }
    assert_eq!(kept_by_f02, 4);

    let names: BTreeSet<&str> = machines.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names.len(), machines.len(), "two machines share a name");
    let hashes: BTreeSet<&str> = machines
        .iter()
        .map(|it| it.profile.profile_hash.as_str())
        .collect();
    // The hash is the probe's fingerprint of the hardware, so the two recordings of the one real
    // machine share theirs, and must: that is what says they are one machine. No other two do.
    let hash_of = |name: &str| {
        machines
            .iter()
            .find(|machine| machine.name == name)
            .map(|machine| machine.profile.profile_hash.clone())
    };
    assert_eq!(hash_of("this-machine"), hash_of("this-machine-full"));
    assert_eq!(
        hashes.len(),
        machines.len() - 1,
        "two machines share a profile hash"
    );

    for machine in &machines {
        if machine.derived_from.is_some() {
            assert!(
                machine.why.as_deref().is_some_and(|why| why.len() > 40),
                "{} does not say what it stands for",
                machine.name
            );
            assert!(
                machine.profile.summary.is_none(),
                "{} inherited a summary derived for another machine",
                machine.name
            );
        }
    }
}

#[test]
fn the_runs_ports_read_the_real_release_for_every_machine() {
    let root = tempfile::tempdir().unwrap();
    let synced = fixtures::sync_release(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let release = synced.kb.release().unwrap();

    for machine in fixtures::machines(&fixtures::eval_dir()).unwrap() {
        let name = &machine.name;
        let site = Site::new(release, &machine.profile);

        // The class comes from the release's own rules, for every machine.
        let described = site.machine();
        assert!(
            described.hardware_class.is_some(),
            "{name}: the class rules derive no class: {:?}",
            site.summary().map(|summary| &summary.warnings)
        );
        assert_eq!(described.profile_hash, machine.profile.profile_hash);
        for line in described.summary.lines() {
            let key = line.split(':').next().unwrap_or_default();
            assert!(
                [
                    "os",
                    "hardware_class",
                    "best_device",
                    "usable_model_memory_bytes",
                    "tags"
                ]
                .contains(&key),
                "{name}: the machine summary carries `{line}`, which is not one of its fields"
            );
        }

        // The engine that loads the catalog's files applies to every one of them.
        assert_eq!(
            site.usable_engines(Slot::Text),
            [KbRef::from("engine.llama-cpp")],
            "{name}"
        );
        assert_eq!(site.usable_engines(Slot::Image).len(), 0, "{name}");
    }
}

#[test]
fn the_plan_prompt_declares_no_placeholder_the_machine_cannot_fill() {
    let root = tempfile::tempdir().unwrap();
    let synced = fixtures::sync_release(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let release = synced.kb.release().unwrap();
    let machines = fixtures::machines(&fixtures::eval_dir()).unwrap();
    let site = Site::new(release, &machines[0].profile);

    let template = site.prompt(RunState::Plan).unwrap();
    assert_eq!(template.id, "prompt.plan");
    assert_ne!(template.placeholders.len(), 0);
    for placeholder in &template.placeholders {
        assert!(
            fill_of(placeholder).is_some(),
            "the knowledge base's PLAN template declares `{{{{{placeholder}}}}}`, and the machine \
             does not know what to fill it with: it would be sent empty"
        );
        assert!(
            template.body.contains(&format!("{{{{{placeholder}}}}}")),
            "`{placeholder}` is declared and not used"
        );
    }
}

#[test]
fn the_prepared_questions_reasons_pins_and_excerpts_are_the_releases_own() {
    let root = tempfile::tempdir().unwrap();
    let synced = fixtures::sync_release(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let release = synced.kb.release().unwrap();
    let machines = fixtures::machines(&fixtures::eval_dir()).unwrap();
    let machine = machines
        .iter()
        .find(|machine| machine.name == "this-machine")
        .unwrap();
    let site = Site::new(release, &machine.profile);

    let questions = site.questions();
    assert_eq!(questions.len(), 13, "every prepared question is readable");
    assert!(
        questions
            .iter()
            .all(|question| !question.options.is_empty() && question.options.len() <= 5)
    );
    assert_eq!(site.reasons().len(), 21);

    // A model file's pin, and what it costs on this machine's volumes.
    let entry = &site.catalog().entries[0];
    let file = &entry.artifacts[0];
    let pin = site.pin(&file.artifact).unwrap();
    assert_eq!(Some(pin.bytes), file.bytes);
    assert_ne!(pin.licence.len(), 0);
    assert_ne!(pin.hosts.len(), 0);
    let disk = site.disk(&file.artifact).unwrap();
    assert_eq!(Some(disk.download_bytes), file.bytes);
    assert_eq!(
        disk.target, None,
        "the recorded desktop marks no volume as the model store, and the disk plan says so"
    );
    assert!(site.pin(&KbRef::from("no.such.pin")).is_none());
    assert!(site.disk(&KbRef::from("no.such.pin")).is_none());

    // The first call of a slot is briefed with the guides that decide what it decides.
    let briefing = site.briefing("text");
    assert_ne!(briefing.len(), 0);
    assert!(briefing.len() <= 3);
    assert!(briefing.iter().all(|snippet| snippet.kind == "brief"));
    let found = site.search("quantisation", 2);
    assert!(!found.is_empty() && found.len() <= 2);

    // And the estimator answers for every candidate of the catalog: ranked or kept out, never
    // dropped in silence.
    let mut request = RankRequest::new(Intent::Balanced, Slot::Text);
    request.engines = Some(site.usable_engines(Slot::Text));
    let ranking = site.rank(&request);
    assert_eq!(ranking.slot, Slot::Text);
    let files: usize = site
        .catalog()
        .entries
        .iter()
        .map(|entry| {
            entry
                .artifacts
                .iter()
                .map(|file| file.engines.len())
                .sum::<usize>()
        })
        .sum();
    assert_eq!(ranking.ranked.len() + ranking.filtered.len(), files);
}

/// The ranking a view of the catalog is served is the one the command plans from (spec F09,
/// D-F09-36): one function composes the question, and a run with no brain chooses the first
/// candidate of the very ranking that question gets outside any run.
#[test]
fn the_catalog_judged_for_a_machine_is_the_ranking_a_run_plans_from() {
    let root = tempfile::tempdir().unwrap();
    let bench = fire_eval::Bench::open(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let release = bench.release().unwrap();
    let machines = fixtures::machines(&fixtures::eval_dir()).unwrap();
    // Two machines: one the engine of this release has a variant of its recipes for, and one it
    // has none for.
    for (name, offered) in [("desktop-16gb", true), ("linux-nvidia-server", false)] {
        let machine = machines
            .iter()
            .find(|machine| machine.name == name)
            .expect("one of the gate's machines");
        ranking_and_run(&bench, release, machine, offered);
    }
}

fn ranking_and_run(
    bench: &fire_eval::Bench,
    release: &fire_kb::Release,
    machine: &fixtures::Machine,
    offered: bool,
) {
    let site = Site::new(release, &machine.profile);
    let constraints = fire_agent::Constraints::default();

    // The question states what only this crate reads out of the release and the probe.
    let request = fire_agent::rank_request(&site, Intent::Balanced, Slot::Text, &constraints);
    assert!(
        request
            .engines
            .as_ref()
            .is_some_and(|engines| !engines.is_empty()),
        "no engine is stated"
    );
    assert_eq!(
        request.backends.len(),
        1,
        "the backend of the engine on this machine's card is stated"
    );
    let judged = site.ranking(Intent::Balanced, Slot::Text, &constraints);
    assert_eq!(judged, site.rank(&request), "one question, one answer");

    let brain = fire_brain::open(
        &fire_brain::selection::BrainSelection::none(),
        fire_brain::OpenContext::new(),
    )
    .unwrap();
    let made = bench
        .run(
            release,
            machine,
            Intent::Balanced,
            &[Slot::Text],
            brain.as_ref(),
        )
        .unwrap();
    let first = judged
        .ranked
        .first()
        .expect("the machine is offered something");
    // Where the engine has a variant, the run chooses the first candidate of that very ranking.
    // Where it has none, the ranking is the same and no choice is made: the recipes are not
    // offered, and the plan is incomplete (spec F09, D-F09-46).
    let expected = offered.then(|| fire_agent::candidate_id(&first.candidate));
    assert_eq!(
        made.choices,
        [("text".to_owned(), expected)],
        "{}: the run did not plan from the ranking a view would be served",
        machine.name
    );
}

/// What a pin does not say is carried as not said (spec F09, D-F09-40). In release 53 no pin
/// states whether its licence has to be accepted before the download, and every pin states that
/// it is not gated: the first has to arrive absent, the second as the "no" that was written.
/// Release 66 states all three for every pin, so this is read over release 53, which stays
/// beside it for exactly this: a release without a later field means what it meant before.
#[test]
fn a_pin_that_does_not_say_is_not_read_as_a_pin_that_says_no() {
    let root = tempfile::tempdir().unwrap();
    let bench = fire_eval::Bench::open(&fixtures::release_dir("edge-53"), root.path()).unwrap();
    let release = bench.release().unwrap();
    let machines = fixtures::machines(&fixtures::eval_dir()).unwrap();
    let machine = machines
        .iter()
        .find(|machine| machine.name == "linux-nvidia-server")
        .unwrap();
    let site = Site::new(release, &machine.profile);
    let ranking = site.ranking(
        Intent::Balanced,
        Slot::Text,
        &fire_agent::Constraints::default(),
    );
    let artifact = &ranking.ranked.first().unwrap().candidate.artifact;
    let pin = site.pin(artifact).expect("a ranked model file is pinned");
    assert_eq!(
        pin.requires_acceptance, None,
        "the pin does not say, and that is not `false`"
    );
    assert_eq!(pin.gated, Some(false), "the pin says so");
    // The download's own facts say the same, with the code of what is not known, and raise no
    // consent for a thing nobody stated.
    let download = pin
        .download
        .expect("the release's reader computes the download's facts");
    assert_eq!(download.requires_acceptance, None);
    assert!(
        download
            .notes
            .contains(&fire_types::action::DownloadNote::AcceptanceNotStated),
        "{:?}",
        download.notes
    );
    assert!(
        !download
            .flags
            .contains(&fire_types::kb::ConsentFlag::Licence)
    );

    // And the review of a plan with that download says that it is not known.
    let brain = fire_brain::open(
        &fire_brain::selection::BrainSelection::none(),
        fire_brain::OpenContext::new(),
    )
    .unwrap();
    bench
        .run(
            release,
            machine,
            Intent::Balanced,
            &[Slot::Text],
            brain.as_ref(),
        )
        .unwrap();
    let runs = root.path().join("runs");
    let run = std::fs::read_dir(&runs)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let review: serde_json::Value =
        serde_json::from_slice(&std::fs::read(run.join("review.json")).unwrap()).unwrap();
    let download = &review["downloads"][0];
    assert!(download.get("requires_acceptance").is_none(), "{download}");
    assert_eq!(download["gated"], false);
    let notes = review["notes"].as_array().unwrap();
    assert!(
        notes.iter().any(|note| note["code"] == "consent_not_known"
            && note["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("licence has to be accepted"))),
        "the review does not say that it is not known: {notes:?}"
    );
}

/// One select function (spec F09, D-F09-45; F04, A-F04-6): on every machine of the evaluation
/// set, the variant a plan names for an engine is the one `fire_recipe::select` selects for
/// that engine's install recipe, over the facts a recipe reads — and where it selects none, the
/// choice lists nothing and says the code.
#[test]
fn a_plan_names_the_variant_select_selects_on_every_machine() {
    use fire_kb::{ChainedFacts, Facts, JsonFacts, ProfileSummary};

    let root = tempfile::tempdir().unwrap();
    let synced = fixtures::sync_release(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let release = synced.kb.release().unwrap();
    let machines = fixtures::machines(&fixtures::eval_dir()).unwrap();
    let (mut offered, mut unoffered) = (BTreeSet::new(), BTreeSet::new());
    for machine in &machines {
        let site = Site::new(release, &machine.profile);
        // The facts a recipe's condition reads, put together here and not taken from the site:
        // what the class rules derive, then the profile with its best device.
        let probed = fire_kb::profile_facts(&machine.profile);
        let summary = release
            .class_rules()
            .map(|rules| fire_kb::summarise(rules, &probed));
        let derived = summary.as_ref().map_or_else(
            || JsonFacts::new(serde_json::json!({})),
            ProfileSummary::as_facts,
        );
        let bound = summary
            .as_ref()
            .and_then(|summary| summary.best_device_id.as_deref())
            .and_then(|device| probed.with_device(device));
        let profile: &dyn Facts = bound.as_deref().unwrap_or(&probed);
        let facts = ChainedFacts::new(vec![&derived as &dyn Facts, profile]);

        let ranking = site.ranking(
            Intent::Balanced,
            Slot::Text,
            &fire_agent::Constraints::default(),
        );
        for engine in site.usable_engines(Slot::Text) {
            let Some(entry) = release.recipe(&format!("{engine}/install")) else {
                continue;
            };
            let recipe = fire_recipe::read(entry).unwrap();
            let selected =
                fire_recipe::select(&recipe, release, &facts, &fire_recipe::Capabilities::m3());
            let expected = selected.variant().map(|variant| variant.id.clone());
            for ranked in ranking
                .ranked
                .iter()
                .filter(|ranked| ranked.candidate.engine == engine)
            {
                let found = site.steps(&Serving::of("text", ranked));
                assert_eq!(found.variant, expected, "{}", machine.name);
                if expected.is_some() {
                    assert_eq!(found.blockers, Vec::new(), "{}", machine.name);
                    assert_ne!(found.actions.len(), 0, "{}", machine.name);
                    offered.insert(machine.name.clone());
                } else {
                    let code = serde_json::to_value(selected.code().unwrap()).unwrap();
                    assert!(
                        found.blockers[0].detail.starts_with(code.as_str().unwrap()),
                        "{}: {}",
                        machine.name,
                        found.blockers[0].detail
                    );
                    assert_eq!(found.actions.len(), 0, "{}", machine.name);
                    unoffered.insert(machine.name.clone());
                }
            }
        }
    }
    // The set holds both kinds of machine, or this proves half of what it says.
    assert_ne!(offered.len(), 0, "no machine the engine has a variant for");
    assert_ne!(
        unoffered.len(),
        0,
        "no machine the engine has no variant for"
    );
    assert!(offered.is_disjoint(&unoffered));
}

/// What the release's recipes make of a choice (spec F09, D-F09-44 and D-F09-46). Until release
/// 66 the engine's article declared no recipe, and this was three lines saying that it has no
/// step; now it has the three of the first path.
#[test]
fn an_engines_recipes_resolve_to_one_list_of_actions_or_say_why_not() {
    let root = tempfile::tempdir().unwrap();
    let synced = fixtures::sync_release(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let release = synced.kb.release().unwrap();
    let machines = fixtures::machines(&fixtures::eval_dir()).unwrap();
    let machine = machines
        .iter()
        .find(|machine| machine.name == "this-machine")
        .unwrap();
    let site = Site::new(release, &machine.profile);

    // The engine's article declares the three recipes of the first path in this release. For a
    // choice on this machine, which the engine has a variant for, they resolve to one list of
    // actions: the install, the model into the store, serve and verify. Nothing stands in the way.
    let entry = &site.catalog().entries[0];
    let serving = Serving {
        slot: "text".to_owned(),
        engine: KbRef::from("engine.llama-cpp"),
        model: KbRef::from(entry.model.id.as_str()),
        artifact: entry.artifacts[0].artifact.clone(),
        serve: fire_types::ServeFacts {
            context: Some(4096),
            sequences: Some(1),
            ..fire_types::ServeFacts::default()
        },
        claim: None,
        with_engine: true,
        first: 1,
        retried: fire_agent::Retried::new(),
    };
    let steps = site.steps(&serving);
    assert_eq!(steps.blockers, Vec::new());
    let recipes: Vec<&str> = steps
        .steps
        .iter()
        .map(|step| step.recipe.as_str())
        .collect();
    assert_eq!(
        recipes,
        [
            "engine.llama-cpp/install",
            "store/model",
            "engine.llama-cpp/serve",
            "engine.llama-cpp/verify"
        ]
    );
    assert_eq!(steps.actions.len(), 13);
    assert_eq!(steps.preview.len(), 13);
    let numbers: Vec<u32> = steps.actions.iter().map(fire_types::Action::n).collect();
    assert_eq!(numbers, (1..=13).collect::<Vec<u32>>());
    assert_eq!(steps.variant, steps.steps[0].variant);
    assert!(steps.variant.is_some());
    // The same engine as the second slot of a plan: its own recipes are not listed again, and
    // the actions are numbered on from where the plan stands.
    let second = site.steps(&Serving {
        with_engine: false,
        first: 14,
        ..serving.clone()
    });
    assert_eq!(second.steps.len(), 3);
    assert_eq!(second.actions.first().map(fire_types::Action::n), Some(14));

    // On a machine of another platform the engine has no variant: the recipes are not offered,
    // the choice lists nothing, and what stands in the way names the code.
    let elsewhere = machines
        .iter()
        .find(|machine| machine.name == "linux-nvidia-server")
        .unwrap();
    let refused = Site::new(release, &elsewhere.profile).steps(&serving);
    assert_eq!(refused.steps.len(), 0);
    assert_eq!(refused.actions.len(), 0);
    assert_ne!(refused.blockers.len(), 0);
    for blocker in &refused.blockers {
        assert_eq!(blocker.code, fire_agent::ViolationCode::Recipe);
        assert!(
            blocker.detail.starts_with("VARIANT_NONE: "),
            "{}",
            blocker.detail
        );
        // It names the variant that came nearest and the first condition it misses, with the
        // machine's value (spec F04, D-F04-186; the knowledge base's `R-K15-11`).
        assert!(
            blocker.detail.contains("That variant comes nearest"),
            "{}",
            blocker.detail
        );
    }
}

/// What a tuning of a choice can vary (spec F06, D-F06-41): the knobs of the release's tuning
/// article for the engine that are parameters of the recipe that registers the instance, each
/// with the plan's own value first; every other knob is left out with why. The one list the
/// article names that Fire computes — the counts of physical cores — is the machine's: one
/// value on a machine whose cores are all of one kind, two on one with cores of two kinds.
#[test]
fn a_tuning_varies_the_knobs_that_are_parameters_of_the_recipe_that_registers_the_instance() {
    let root = tempfile::tempdir().unwrap();
    let synced = fixtures::sync_release(&fixtures::release_dir(RELEASE), root.path()).unwrap();
    let release = synced.kb.release().unwrap();
    let machines = fixtures::machines(&fixtures::eval_dir()).unwrap();
    let space_on = |name: &str| {
        let machine = machines
            .iter()
            .find(|machine| machine.name == name)
            .unwrap();
        let site = Site::new(release, &machine.profile);
        let entry = &site.catalog().entries[0];
        site.tuning(&Serving {
            slot: "text".to_owned(),
            engine: KbRef::from("engine.llama-cpp"),
            model: KbRef::from(entry.model.id.as_str()),
            artifact: entry.artifacts[0].artifact.clone(),
            serve: fire_types::ServeFacts {
                context: Some(4096),
                sequences: Some(1),
                ..fire_types::ServeFacts::default()
            },
            claim: None,
            with_engine: true,
            first: 1,
            retried: fire_agent::Retried::new(),
        })
    };
    let int = fire_types::action::ParamValue::Int;

    let one_kind = space_on("desktop-16gb");
    assert_eq!(one_kind.article, Some(KbRef::from("tuning.llama-cpp")));
    assert_eq!(one_kind.recipe, Some(KbRef::from("engine.llama-cpp/serve")));
    // The article states no box and no stop rule of its own: the policy's stand.
    assert_eq!(
        (one_kind.budget_seconds, one_kind.stop_gain_below_percent),
        (None, None)
    );
    let knobs: Vec<(&str, &[fire_types::action::ParamValue])> = one_kind
        .knobs
        .iter()
        .map(|knob| (knob.name.as_str(), knob.values.as_slice()))
        .collect();
    assert_eq!(knobs, [("threads", &[int(4)][..])]);
    let left_out: Vec<(&str, &str)> = one_kind
        .left_out
        .iter()
        .map(|(knob, code)| (knob.as_str(), code.as_str()))
        .collect();
    assert_eq!(
        left_out,
        [
            ("fit", "NOT_A_PARAMETER"),
            ("kv_type", "NOT_A_PARAMETER"),
            ("flash_attention", "NOT_A_PARAMETER"),
            ("moe_cpu", "NOT_A_PARAMETER"),
            ("gpu_layers", "NOT_A_PARAMETER"),
            ("slots", "NOT_A_PARAMETER"),
        ]
    );

    // Cores of two kinds: the plan's own count — the fastest kind's — then all of them.
    let two_kinds = space_on("cpu-only-8gb-laptop");
    assert_eq!(two_kinds.knobs.len(), 1);
    assert_eq!(two_kinds.knobs[0].values, [int(2), int(10)]);
}
