---
title: "With Ever One"
description: "Ever Fire works alone. Ever One will use it to turn a machine into an inference node, through the same command line and local API anyone uses. Fire never depends on Ever One."
sidebar_position: 7
---

## Fire works alone

Ever Fire needs nothing else from Ever. On its own, it does its whole job on the machine it runs on.

## Fire as an inference node

[Ever One](https://one-docs.ever.co) will use Fire to turn a machine into an inference node. **Fire's side of it is
built** ([Managed by a controller](/managed-mode)): attaching a machine, the controller's own token and its policy,
setups approved by that policy, restarts in the controller's window, updates only the controller applies, the
model endpoint on an address of the controller's network with TLS, and the counts the controller reads. Ever One's
own agent that uses them is Ever One's to build, and runs on Linux first; Fire needs no change when it runs on
Windows and macOS too. What is decided:

- **One public surface.** A controller — Ever One first, but any program that looks after machines — uses the
  `fire` command and the [local API](/local-api) that a person, the dashboard and a script use. There is no private
  hook.
- **Fire contacts nobody.** The controller's own program on the machine talks to Fire on the loopback address and
  carries what it learns onwards. Fire opens no connection to a controller and holds no credential of one. A
  controller reads Fire's health and usage by asking; Fire never pushes them.
- **You see it, and you can take the machine back.** Attaching a machine is shown wherever Fire shows its state,
  asks for consent, can do no more than reviewed recipes allow, and can be undone with `fire detach`.

Nothing about Ever One changes what Fire does or sends until a machine is attached. See [Privacy](/privacy).

## How Ever One attaches a machine

Ever One is the first controller of [Managed by a controller](/managed-mode): its agent on the machine attaches
Fire with an attachment request and keeps the controller token in a file of its own. The agent reads what it needs
on the loopback address and carries it to Ever One. Everything a controller can do is open to any other program the
same way, and the machine's owner ends it with `fire detach`.

## The dependency goes one way

Ever One depends on Fire. Fire never depends on Ever One.

## One machine per Fire

In v1, one Fire looks after one machine. Managing many machines is Ever One's job.
