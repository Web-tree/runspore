# C25 — The Wasm action contract

Design record of the ticket "Design the WebAssembly action contract" (#244) on the spore distribution map (#240), held on 2027-01-01. It fixes what a WebAssembly component must be to serve as an action that only computes, and what the host does with one. **A Wasm action exports one function, from input and parameters to an outcome and output, and imports nothing. It is always `pure`. Its compiled form is kept, and is made when a spore is installed.**

The interface is `contracts/wit/action/action.wit`, a proposal until the host runs it (#254). It builds on [C23](c23-actions-as-a-deliverable.md): this is one binding of an action, and the signature is the same as any other's.

## Locked decisions

### L1. Rust and JavaScript are both first class at launch (Max)

**Decision.** Each gets a kit, an example spore and a place in the guide before the marketplace opens (#255, #256). Any language that builds a component of this world works too; it only has no kit.

Rejected: *Rust first* and *Rust only*. Both ship sooner and leave out most web developers.

The cost is measured below: a JavaScript action carries its engine, and is large and slow to compile the first time.

## Evidence

A throwaway action, counting words, was written in Rust and in JavaScript (`componentize-js` 0.25.1 with every optional feature off) and run with Wasmtime 52 under the host's settings for step runners (`deterministic_config`, 64 MiB of memory, 2 × 10⁹ units of fuel). It ran in a program outside this repository, on a machine of 4 cores under heavy load, so the times are upper bounds. A lasting test comes with #254.

| | Rust | JavaScript |
| --- | --- | --- |
| Size | 78 KB | 11.3 MB |
| Imports | none | none |
| Compile | 0.3 s | 70 s |
| One call | 0.1 to 0.2 ms | 2 to 72 ms |
| Fuel of one call | about 5 thousand | about 1.4 million |
| Peak memory | 1.1 MiB | 9.1 MiB |
| An endless loop | stopped by fuel after 0.6 s | the same |

Both gave the same outcome, output and failure for the same input.

## Routine choices

### R1. One function, JSON in and out

`run(input, params) -> result<answer, failure>`. Input, parameters and output are canonical JSON text, as a step runner's are (#233). Typed WIT for each action would need a WIT package per action, and the signature's schemas already say the shape. The function gets no run ID, attempt or effect key: it has no effect to key, and a result that depended on one would not be pure.

### R2. No imports, so no grants

A component that imports anything is refused with `component.import-unsupported`, which names the import. WASI is not offered in any part: clocks and random numbers would make a retry answer differently. `grants`, `passToken` and `async` on such an action are refused.

An action that needs a file, a network or a program is a `command` action or a step runner, and installing it asks (C23 L2).

### R3. The effect is `pure`

The host knows this from R2, so a signature that says anything else is refused. A step that runs one is always safe to run again.

### R4. The kind stays `component`, and the world tells them apart

`{"kind": "component", "module": "resize.wasm"}` names a step runner when the component exports `runspore:runner/step`, and a Wasm action when it exports `runspore:action/compute`. Exporting both, or neither, is `component.invalid`. A Wasm action is not async: the worker calls it and takes its result, as a `native` function's.

`spore capabilities` lists `runspore:action/action@0.1.0` in `componentWorlds`. A host without it reports the step as `capability-missing`; a `spore` from before this contract refuses the module as `component.invalid`.

### R5. Limits

| Limit | Value | Passing it |
| --- | --- | --- |
| Memory | 64 MiB, as a step runner's | `component.memory`, not retryable |
| Fuel | 2 × 10¹⁰ units, about 6 s on the machine above (worked out from the loop, not measured) | `component.watchdog`, not retryable |
| Time | `timeoutMs`, default 60 s | `component.timeout`, retryable: it depends on the machine |
| Output | 64 KiB, as any result's | `component.output-too-large`, not retryable |
| A trap | | `component.trap`, not retryable |

Fuel is ten times a step runner's, because computing is the whole of this action's work. Each is a `Failure` and counts as a try, never an unknown outcome: nothing outside can have happened. All but the time limit give the same result every time, so another try is pointless.

Each call gets a fresh instance, as the kernel does.

### R6. Compiled code is kept, and made at install

70 seconds in the middle of a run is not acceptable, and compiling again in each worker would repeat it. So:

- The host keeps compiled components in `$SPORE_HOME/compiled/`, where the compiled kernel already is, under the same rule: never inside a checkout, since it holds native code.
- `spore add`, `install` and `update` compile the components they bring, after the lock is written. A failure there is a warning. `spore run` of a spore that is no dependency compiles before it starts the run.
- A worker that finds none compiles it before it claims the step, so compiling never uses up a try's time.

Compiling reads a component and runs none of it, so installing still runs nothing (`spec/spore.md` I1).

### R7. Checking its own parameters (#108)

Not in this version. `paramsSchema` in the signature covers what a schema can say, and the build checks it. An optional `validate` export can be added to the world later without breaking an action that lacks it.

### R8. Signals

A Wasm action runs to its end and accepts no signal.

## Not in this version

- **Large or binary data.** Input and output are JSON, at most 64 KiB out. Resizing an image is work for a `command` action until steps can pass blobs.
- **A network or file grant** for a compute action.
- **Sharing one JavaScript engine** between actions, which would make each far smaller.

## Left to later tickets

- The host's runner, `spec/host.md`, `spec/dot.md` and the settings schema: #254.
- The kits: #255 and #256. The guide and local tools: #257.
