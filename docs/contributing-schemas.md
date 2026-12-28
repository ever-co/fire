---
title: "Schemas across the two repositories"
description: "The Rust types in fire-types are the source of truth for the knowledge base's shapes. How the generated schemas and the knowledge-base repository's copies are kept in step, and what to do when they drift."
sidebar_position: 14
---

Ever Fire is two repositories that have to agree about one format:

- **`ever-co/fire`** reads a compiled knowledge-base bundle. The crate that does it, `fire-kb`, is the trust boundary for everything Fire knows.
- **`ever-co/fire-kb`** writes one. Its tools validate the sources, compile the indices, build the archive, and sign the manifest.

If the two ever disagree about a field name, an enumeration member or a hash pattern, the failure shows up as a refused release on someone's machine. So the agreement is checked, not assumed.

## Who owns which shape

From milestone M1, the **Rust types are the source of truth** for the shapes Fire reasons about, and `ever-co/fire-kb/schema/1/` carries their generated output rather than hand-written copies:

| Owned by `fire-types` (`crates/fire-types/src/kb/`) | Still the knowledge base's own |
|---|---|
| `manifest.schema.json`, `latest.schema.json` | the per-type article schemas (`article-engine`, `article-model`, …) |
| `index-articles`, `index-recipes`, `index-data` | `recipe.schema.json`, `service`, `adapter` — read through Rust types (below) |
| `predicate.schema.json`, `class-rules.schema.json`, `policy-hosts.schema.json` | `bench-profile`, `result-row`, `artifacts` — read through Rust types (below) |
| the enumerations and id patterns of `common.schema.json` | `scan`, `run-log`, the `agent-*` and `brains`/`providers` files, and everything else under `schema/1/` |

The right-hand column describes what an **author** writes, and there the knowledge base's schema is the contract. Fire reads several of those shapes through Rust types of its own: the recipe, the service definition and the adapter through closed types (`fire_types::recipe`, `fire_types::service`; see [Closed shapes](#closed-shapes-the-recipe-the-service-definition-the-adapter)); the benchmark profile and the result row through `fire_types::kb::bench`; and the fields of a pin it reads by name. The row Fire shares with the knowledge base (`ShareRow`, in `fire_types::telemetry`) is the result row without the five fields the ingest fills — `row_id`, `submitted`, `source`, `source_url` and `licence` — and closed.

A Rust type does not move a shape to the left-hand column. Where a type and the knowledge base's schema disagree, the schema wins and the type is changed, as for the [shapes below](#shapes-fire-reads-and-the-knowledge-base-still-owns); the drift test's contract points catch the disagreement.

## Changing a shape

1. Change the Rust type under `crates/fire-types/src/kb/`.
2. Regenerate the checked-in schemas and commit them:

   ```text
   FIRE_UPDATE_SCHEMAS=1 cargo test -p fire-types --test kb_schema_drift
   ```

   They land in `schemas/kb/`, beside `schemas/` which spec F01 owns the same way.
3. If the shape is one of the knowledge base's **contract points** (below), update that repository's copy in the same change, and run the cross-repository half of the test.

## The two halves of the drift test

`cargo test -p fire-types --test kb_schema_drift` runs all three:

- **Inside this repository.** `schemas/kb/*.schema.json` must be exactly what the types generate. A file that differs, is missing, or is there without a type behind it fails.
- **Across the two repositories.** When `FIRE_KB_SCHEMA_DIR` names a checkout of the knowledge base's `schema/1/`, the test compares a list of **contract points** with that repository's copies:

  ```text
  FIRE_KB_SCHEMA_DIR=../fire-kb/schema/1 cargo test -p fire-types --test kb_schema_drift
  ```

  ```text
  161 contract points checked against ../fire-kb/schema/1
  ```

  Without the variable it prints a notice and skips that half, because this repository's pipeline has one checkout.
- **Against the signed schema, on every run.** The contract points of the recipe, the service definition, the adapter and the pin are never skipped. Without the variable they are compared with a copy of the knowledge base's schema files kept in `crates/fire-types/tests/kb/schema-1/`, copied byte for byte from the commit its README names; with the variable, with that checkout.

  ```text
  111 contract points of the recipe, the service definition, the adapter and the pin checked against …/tests/kb/schema-1
  ```

A contract point is one of five things, listed in `crates/fire-types/src/kb/schema.rs` and, for the recipe, the service definition and the adapter, in `schema_recipes.rs` beside it:

| Point | What is compared |
|---|---|
| an **enumeration** | its members, sorted — `Channel`, `ArticleType`, `Slot`, `ConsentFlag`, `SupplyChain`, `SafetyClass`, `HostRole`, `PinKind`, … |
| a **required set** | the required properties of a shape — the manifest, the pointer, the class rules, an article entry, a recipe entry, an artifact pin, … |
| a **pattern** | the regular expression of a string type — a SHA-256, a minisign key id, a timestamp, a fact path, a path under Fire's roots, a reference to a parameter |
| a set of **properties** | the optional properties of a shape that this crate reads by name — the margins of the thresholds policy's `headroom`, the fields of a term of an engine's `buffers`, the two keys of an engine article the planner reads, the fields of a pin; the knowledge base's schema must state each, and may state more |
| a **closed object** | what the object requires and its whole set of properties, equal in both directions |

A set of properties is compared one way only: the knowledge base's schema must state every property Fire reads, and it may state more. A key added there inside the same major is not a break, and Fire does not read it until the type and the list carry it. It exists because a `required` list says nothing about a shape whose keys are all optional, and yet a key renamed on one side is as silent a break as any: the other side finds nothing and falls back.

The test compares **meaning, not bytes**: a schema generated from Rust and one written by hand are never byte-identical, and trying to make them so would be a worse test, not a better one.

## Closed shapes: the recipe, the service definition, the adapter

A recipe, a service definition and an adapter are read through types that refuse a field they do not name (`fire_types::recipe`, `fire_types::service`), because the schema's own objects are closed: an unknown field there is a mistake, not an extension. That is why the whole set of properties of each object is a contract point. A property the knowledge base adds and Fire does not name would make Fire refuse a valid recipe; one Fire names and the knowledge base does not state would never be written. Either fails the test before it fails on a machine.

A change to one of these shapes therefore lands in both repositories together: the schema file in the knowledge base, the type and its row in `schema_recipes.rs` here, and a fresh copy of the schema file in `tests/kb/schema-1/`.

## Shapes Fire reads and the knowledge base still owns

A model entry, a model family, the intents, thresholds and licences policies and a row of the estimator's prior table are still written to the knowledge base's own schema files (`article-model`, `article-family`, `policy-intents`, `policy-thresholds`, `policy-licences`, `result-priors`). From milestone M2 Fire has Rust types for them too (`fire_types::kb::model`, `fire_types::kb::policy`, `fire_types::kb::priors`), because the catalog, the memory planner, the speed estimator and the ranking reason about their fields.

For these shapes the direction is the other way round: **the knowledge base's schema is the contract, and the Rust type follows it.** If the two disagree, the type is wrong. Their enumerations and required sets are contract points like any other, so the cross-repository half of the drift test catches a disagreement.

The indices still carry the model entries and the policy blocks as open JSON, and the types are read out of them one entry at a time (`ModelEntry::from_meta`, `IntentsPolicy::from_open`, …). A release with one entry that a slightly older Fire cannot read therefore still loads, and the catalog reports that entry instead of refusing the release. The prior table is the exception: it is typed in the index itself, because the order of its rows is the rule — the first row that applies is the prior — and a table with a row that does not read cannot be applied in order.

## Reading a real release through the types

A type written from a schema can still disagree with what the compiler writes. `tests/kb_compiled_release.rs` reads a real release:

```text
FIRE_KB_INDEX_DIR=<state root>/kb/releases/<n>/index cargo test -p fire-types --test kb_compiled_release -- --nocapture
```

```text
10 model entries, 5 families, 19 prior rows and a ladder of 16 labels read from …/kb/releases/66/index
6 recipes with steps of 6 kinds read from …/kb/releases/66/index
1 service definitions and 1 adapters read from …/kb/releases/66/index
39 pins, 1 of which state what they unpack to, read from …/kb/releases/66/index
```

Point it at the `index/` folder of a compiled bundle or of a synced release. Every model entry, family, policy block and prior row in it must read; so must every recipe, service definition and adapter, each through its closed type, and each must come back out of the type as it went in. The message names the ones that do not. Without the variable the test reads the release this repository keeps a whole copy of, in `crates/fire-types/tests/kb/edge-66/`.

The knowledge-base files under `crates/*/tests/kb/` are copied out of compiled releases, never written by hand, and each folder says which commit it was compiled from.

## When it fails

The message names the point, the file, the JSON pointer and both sides:

```text
Slot: common.schema.json/$defs/slot/enum has ["embeddings", "image", …], fire-types has [… "realtime"]
```

Change the **Rust type** if the knowledge base is right, or the knowledge base's copy if the type is right — but change one of them. A contract point that disagrees is a release that will be refused.

## Adding a contract point

When a shape moves into `fire-types`, add it to `ENUMERATIONS`, `REQUIRED`, `PATTERNS` or `PROPERTIES` in `crates/fire-types/src/kb/schema.rs`, naming the knowledge-base file and the JSON pointer it must agree with. A closed object goes into `OBJECTS` in `schema_recipes.rs`, with what it requires and every property it has. The test then covers it from the next run, and a unit test beside each table fails when the table and the type disagree.

## Where this is going

The cross-repository half runs by hand, with a checkout of the knowledge base's `schema/1/` named by `FIRE_KB_SCHEMA_DIR` (above). Running it on every pull request of either repository needs a pipeline that has both checkouts.
