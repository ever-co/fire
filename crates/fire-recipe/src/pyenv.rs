// SPDX-License-Identifier: Apache-2.0
//! What a `py_env` step needs of the release and of its variant (spec F04, D-F04-160,
//! D-F04-161): the runtime article that says how its tool builds an environment, the earlier
//! `unpack` that made the tool's folder, and a lock the release ships. Selection passes over a
//! variant that lacks one, and resolve reads the same answer, so a plan never holds a `py_env`
//! that cannot be carried out.

use fire_kb::Release;
use fire_types::action::PyEnvArg;
use fire_types::kb::{ArticleStatus, ArticleType, ArtifactPin};
use fire_types::recipe::{
    ArtifactRef, FolderPath, PyEnvStep, RecipeStep, RecipeVariant, Rollback, UnpackStep,
};

use crate::class::pin;

/// A `py_env` step's parts, found.
pub(crate) struct Parts<'a> {
    /// The article's argument array, each placeholder typed.
    pub(crate) args: Vec<PyEnvArg>,
    /// The tool's pin.
    pub(crate) tool: &'a ArtifactPin,
    /// The lock's pin: a file of the bundle.
    pub(crate) lock: &'a ArtifactPin,
    /// The earlier step that unpacks the tool.
    pub(crate) unpack: &'a UnpackStep,
    /// The tool's program, as its article names it (D-F04-173). `None`: the folder's one.
    pub(crate) program: Option<String>,
    /// The interpreter's pin and its program inside the environment (D-F04-174). `None`: the
    /// tool makes the interpreter.
    pub(crate) interpreter: Option<(&'a ArtifactPin, String)>,
}

/// The parts of `step`, a step of `variant`, or the sentence that says which is missing.
pub(crate) fn parts<'a>(
    release: &'a Release,
    variant: &'a RecipeVariant,
    step: &'a PyEnvStep,
) -> Result<Parts<'a>, String> {
    let Some(tool) = pin(release, &step.tool) else {
        return Err(format!(
            "the tool `{}` is not a pin of the release",
            step.tool
        ));
    };
    let (args, program) = interface(release, tool.id.as_str())?;
    let unpack = unpacked_before(variant, step)?;
    let interpreter = match (&step.interpreter, &step.interpreter_bin) {
        (None, None) => None,
        (Some(interpreter), Some(bin)) => {
            let Some(found) = pin(release, interpreter) else {
                return Err(format!(
                    "the interpreter `{interpreter}` is not a pin of the release"
                ));
            };
            if !fetched_before(variant, step, interpreter) {
                return Err(format!(
                    "the interpreter `{interpreter}` is not fetched by an earlier step of the \
                     variant"
                ));
            }
            Some((found, bin.as_str().to_owned()))
        }
        _ => {
            return Err(
                "the step states one of `interpreter` and `interpreter_bin` without the other"
                    .to_owned(),
            );
        }
    };
    if interpreter.is_none() && args.contains(&PyEnvArg::Interpreter) {
        return Err(
            "the tool's runtime article hands it `{interpreter}`, and the step states no \
             interpreter"
                .to_owned(),
        );
    }
    let shipped = match &step.lock {
        ArtifactRef::Id(id) => release
            .artifact(id.as_str())
            .filter(|entry| entry.bundle_path.is_some() && entry.pin.urls.is_empty()),
        ArtifactRef::Param(_) => None,
    };
    let Some(lock) = shipped else {
        return Err(format!(
            "the lock `{}` is not a file of the release's bundle, and a lock is read from there",
            step.lock
        ));
    };
    Ok(Parts {
        args,
        tool,
        lock: &lock.pin,
        unpack,
        program,
        interpreter,
    })
}

/// Whether `variant`'s list that holds `step` fetches `artifact` before it (D-F04-174).
fn fetched_before(variant: &RecipeVariant, step: &PyEnvStep, artifact: &ArtifactRef) -> bool {
    let rollback: &[RecipeStep] = match &variant.rollback {
        Rollback::Auto => &[],
        Rollback::Steps(steps) => steps,
    };
    [variant.steps.as_slice(), &variant.verify, rollback]
        .into_iter()
        .find_map(|list| {
            let at = list.iter().position(
                |held| matches!(held, RecipeStep::PyEnv(held) if std::ptr::eq(held, step)),
            )?;
            Some(list[..at].iter().any(
                |earlier| matches!(earlier, RecipeStep::Fetch(fetch) if &fetch.artifact == artifact),
            ))
        })
        .unwrap_or(false)
}

/// Whether an active runtime article that describes `tool` names the tool's program
/// (`py_env.program`; D-F04-173). A tool that is no pin, or that no article describes, names
/// none: selection says that of the step by itself (D-F04-160).
pub(crate) fn names_a_program(release: &Release, tool: &ArtifactRef) -> bool {
    let Some(tool) = pin(release, tool) else {
        return false;
    };
    release.articles().iter().any(|entry| {
        entry.article_type == ArticleType::Runtime
            && entry.meta.status == ArticleStatus::Active
            && entry
                .meta
                .field("pin")
                .and_then(|pin| pin.get("tool"))
                .and_then(serde_json::Value::as_str)
                == Some(tool.id.as_str())
            && entry
                .meta
                .field("py_env")
                .is_some_and(|py_env| py_env.get("program").is_some())
    })
}

/// The argument array the active runtime article whose `pin.tool` is `tool` declares
/// (D-F04-160), with `{dest}` and `{lock}` each at least once, and the program it names
/// (D-F04-173), held to the form of a path inside a folder.
fn interface(release: &Release, tool: &str) -> Result<(Vec<PyEnvArg>, Option<String>), String> {
    let articles: Vec<_> = release
        .articles()
        .iter()
        .filter(|entry| {
            entry.article_type == ArticleType::Runtime
                && entry.meta.status == ArticleStatus::Active
                && entry
                    .meta
                    .field("pin")
                    .and_then(|pin| pin.get("tool"))
                    .and_then(serde_json::Value::as_str)
                    == Some(tool)
        })
        .collect();
    let article = match articles.as_slice() {
        [one] => one,
        [] => {
            return Err(format!(
                "no runtime article of the release says how the tool `{tool}` builds an environment"
            ));
        }
        _ => {
            return Err(format!(
                "more than one runtime article says it describes the tool `{tool}`"
            ));
        }
    };
    let Some(written) = article
        .meta
        .field("py_env")
        .and_then(|py_env| py_env.get("args"))
        .and_then(serde_json::Value::as_array)
    else {
        return Err(format!(
            "the runtime article `{}` declares no `py_env.args`",
            article.id
        ));
    };
    let args = written
        .iter()
        .map(|element| element.as_str().and_then(PyEnvArg::of))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            format!(
                "an argument of the runtime article `{}` is neither a literal nor one placeholder",
                article.id
            )
        })?;
    if !args.contains(&PyEnvArg::Dest) || !args.contains(&PyEnvArg::Lock) {
        return Err(format!(
            "the runtime article `{}` does not hand its tool both `{{dest}}` and `{{lock}}`",
            article.id
        ));
    }
    let program = match article
        .meta
        .field("py_env")
        .and_then(|py_env| py_env.get("program"))
    {
        None => None,
        Some(written) => Some(
            written
                .as_str()
                .and_then(|text| text.parse::<FolderPath>().ok())
                .map(|path| path.as_str().to_owned())
                .ok_or_else(|| {
                    format!(
                        "the runtime article `{}` names a program that is not a path inside a \
                         folder",
                        article.id
                    )
                })?,
        ),
    };
    Ok((args, program))
}

/// The one `unpack` of the tool's pin before `step`, in the list of `variant` that holds it
/// (D-F04-161).
fn unpacked_before<'a>(
    variant: &'a RecipeVariant,
    step: &PyEnvStep,
) -> Result<&'a UnpackStep, String> {
    let rollback: &[RecipeStep] = match &variant.rollback {
        Rollback::Auto => &[],
        Rollback::Steps(steps) => steps,
    };
    let not_unpacked =
        || "the tool is not unpacked by exactly one earlier step of the variant".to_owned();
    for list in [variant.steps.as_slice(), &variant.verify, rollback] {
        let Some(at) = list
            .iter()
            .position(|held| matches!(held, RecipeStep::PyEnv(held) if std::ptr::eq(held, step)))
        else {
            continue;
        };
        let unpacks: Vec<&UnpackStep> = list[..at]
            .iter()
            .filter_map(|earlier| match earlier {
                RecipeStep::Unpack(unpack) if unpack.artifact == step.tool => Some(unpack),
                _ => None,
            })
            .collect();
        return match unpacks.as_slice() {
            [one] => Ok(one),
            _ => Err(not_unpacked()),
        };
    }
    Err(not_unpacked())
}
