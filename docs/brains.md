---
title: "The brain"
description: "The four ways to power an Ever Fire setup: a small model on your own machine, the Ever API, your own provider key, or no model at all. No cloud and no subscription are ever required."
sidebar_position: 3
---

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. This page describes what Fire does with a brain, and what each option sends and where. The commands below work today; the network path they need does not exist in this build yet, and Fire says so when you reach it.

:::

Setting up inference on one machine is a pile of small choices: which engine, which build, which model, which size, how much of it fits in memory, what to do when a step fails. Fire can make every one of those choices on its own, from the knowledge base. A small language model — Fire calls it **the brain** — makes them a little better, by picking among the options Fire has already worked out.

## What a brain is allowed to do

Very little, and that is the point.

The brain never acts. It picks one action from a short, fixed list — "choose this candidate for this slot", "fill this parameter", "pick this alternative", "ask the user this question", "none of these fit" — and every identifier it may name comes from a list Fire built for that one question, out of the signed knowledge base and what the probe found on your machine.

Fire checks every answer itself, for every kind of brain, whatever the provider promises about schemas. An answer that names something Fire did not offer is refused, and a refused answer changes nothing at all.

So a confused — or a manipulated — model can pick a worse option among those Fire offered, and the plan you review shows it. It cannot go beyond them: any other answer is thrown away. Text in a knowledge-base article, in a log line or in a file name cannot become a command, because there is no path from any string a model writes to anything Fire runs.

## Four ways to power setup

| Brain | What it is | What you need | What leaves your machine |
|---|---|---|---|
| **A small local model** | A small server Fire downloads only if you choose this, and stops when setup ends. | Nothing. About 4 GB of free memory and 2 GB of disk. | **Nothing.** |
| **The Ever API** | A hosted brain Ever runs. Free, with a limit per account. | An Ever account. | The minimised context of each question. |
| **Your own key** | A provider you already pay, at its own address or any compatible one. | A key of your own. No command stores one yet: see [Using your own key](#using-your-own-key). | The minimised context of each question. |
| **No model** | Fire takes the knowledge base's default for every choice. | Nothing at all. | **Nothing.** |

## No cloud, no account, ever

The local path and the "no model" path need no account, no key, no sign-in and no network beyond the downloads any install needs. They are not a degraded mode kept for appearances: `fire brain test --brain none` passes on a machine with no network, no knowledge base and nothing installed, and a setup run that takes every default is a setup run that works.

That is also the floor the other three stand on. A brain may only do as well as, or better than, the default — it chooses among candidates Fire already ranked. If the hosted brain runs out of its budget halfway through, or your key stops working, or the local model turns out to be too slow, the run pauses and offers you the other options or the defaults. A setup never fails because a brain did.

## What is sent, for the two that send anything

For the Ever API and for your own key, each question carries:

- a summary of your machine — **without** your host name, your user name, serial numbers, network addresses or any path from your home folder;
- the identifiers of the candidates Fire is choosing between, and the few numbers the choice needs;
- at most three short excerpts from the knowledge base, each labelled with the article it came from;
- the truncated result of the last step, and the brain's own notes.

Never a key. Never the contents of a file. Never the prompts you later send to the models Fire installs for you. The setup view has a **what is sent to the brain** panel showing exactly this, for the question being asked; on the command line, `fire brain test --show-sent` prints the same thing.

## Using your own key

```text
$ fire brain set byok --provider <the provider> --model <a model> --base-url <the provider's address>
$ fire brain test
```

Fire holds no provider address of its own, so you name one — the knowledge base's provider article carries it for the providers it knows. `fire brain set byok` stores the **name** the key is to be kept under, `brain.key.<provider>`, and never the key.

`--key-file <file>` stores the key itself: Fire reads it from the file once into the secret store, under that name, and leaves the file as it is. `fire keys` is something else — it makes, lists and revokes the keys of Fire's own [model endpoint](/model-endpoint).

An address is `https`, or `http` only when it is this machine's loopback address — a program on the same machine, such as a [controller's](/managed-mode) agent; any other `http` address is refused.

**This build does not send a question to your own key yet.** The selection and the key are stored, but the network client a brain asks through is not linked in this build, so a brain with your own key answers that it cannot be reached: a setup that asks it pauses for its brain and offers you the other options or the defaults, as for any brain that does not answer.

Fire's secret store today is `secrets.json`, a file in the state root that only you can read. Keeping keys in your operating system's keychain is planned, with that file as the fallback for a machine that has none — see [State on disk](/state-on-disk#what-is-kept-out-of-the-files). When a key is read, it is read for one request at a time, and it is scrubbed out of everything Fire writes down.

Any address that speaks the common chat-completions shape works, including one on your own network: Fire speaks that shape to your own key, to the Ever API and to the local model alike.

## The local model

Run `fire brain list` after syncing the knowledge base. It checks each model's requirements
against the machine. For example, edge release 519 lists two local setup models.

| Model | Weight file | Minimum memory | Logical cores | Free space on the state volume |
|---|---:|---:|---:|---:|
| MiniCPM5 2B | 1.56 GB | 4 GiB | 2 | 3 GiB |
| Qwen3.5 4B | 2.74 GB | 8 GiB | 4 | 4 GiB |

The download sizes are for the weights alone. Leave room for the server and its working files.
The [catalogue](https://github.com/ever-co/fire-kb/blob/develop/brains/catalogue.yaml)
can change with a release. Check the list on your machine before choosing a model.

If you choose it, Fire downloads a small server and a small model — both pinned by version and checked against a digest — unpacks them inside its own folder, starts the server on your machine only, asks it the setup questions, and stops it when the run ends. Nothing listens outside your machine and nothing is sent anywhere.

The files are kept for next time, because downloading a couple of gigabytes twice is rude; one switch removes them and Fire fetches them again if you need them.

## Signing in, if you choose the Ever API

```text
$ fire auth login          # shows a short code and a web address
$ fire auth status
$ fire auth logout
```

The code is shown in Fire's own output and nowhere else — never in a log or a file. If somebody sends you a code and asks you to type it into a sign-in page, that is not Fire: close it.

You sign in with Ever ID, the account service at `auth.ever.co`; `FIRE_AUTH_PROVIDER=rauthy` picks Rauthy instead. A sign-in made with one is never used with the other. [`fire auth`](/cli#fire-auth) lists the settings.

Signing in grants one narrow permission, used for one thing: asking the hosted brain. Your refresh token is kept in `secrets.json` in the state root, which only you can read (the operating system's keychain is planned), the short-lived access token lives in memory only, and signing out revokes it and removes both from the machine — including when the revocation call itself cannot be made.

The hosted service has a budget per account and device. The limits and the model serving
the Ever API have yet to be published.
