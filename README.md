# M776 NDI: NDI® audio in and out of the MXL pool

The M776 is a set of eight Ward-Beck modules that send and receive audio over NDI. The modules use the NDI SDK's
runtime.

- The XTM shows them under **MOIP → NDI**.
- The Ward-Beck Audio Tap runs them (`/api/ndi`, crate `wbs-ndi`).
- The user asked for them (user, 2026-12-12: "in the MOIP i would like to use the NDI SDK to transmit and recieve NDI").

| Module | What it does |
|---|---|
| **M776 NDI SEND 1 … 4** (foot: NDI OUT) | Sends one MXL flow as an NDI audio source named `<THIS MACHINE> (<NAME>)`. The source has the width and the rate of the flow, in planar 32-bit float. The Tap refuses SEND while the install profile allows no transmitter. |
| **M776 NDI RECEIVE 1 … 4** (foot: NDI IN) | Joins one NDI source (audio only: it asks for no video). It writes the audio into the MXL pool as `wbs-ndi-rx<n>` ("NDI RX n"), with the width and the rate of the source. The flow is always there (silence until audio comes), so that the router and the receivers can patch it. |

## Controls

NDI SEND (a transmitter):

| Control | What it does |
|---|---|
| NAME | Yellow screen: the name on the network (max. 32 characters). Click it to type a name. An empty name gives `WBS NDI <n>`. |
| INPUT | The MXL flow that it sends. Green while it sends. Click it to see the list of flows. The list has no `wbs-ndi-rx<n>` flows, because they make a loop. The Tap also refuses a flow that an NDI RX taking this same transmitter feeds (COMS#2). A pick turns SEND on. |
| SEND | Turns the NDI source on and off. The lamp is green while it sends and red on an error. |
| TAKEN BY | The number of NDI receivers that take the source (`<n> RX`), or `OFF`. |
| Meter | One micro POD-22 bar for each channel (max. 8), in pairs. |

NDI RECEIVE (a receiver):

| Control | What it does |
|---|---|
| SOURCE | The NDI source that it takes. Click it to see each source that the finder hears. A source that is not heard shows `(NOT HEARD)`. A pick turns RECEIVE on; `NO SOURCE` turns it off. |
| RECEIVE | Joins the source and lets it go. The lamp is green while audio comes (a frame in the last 1 s) and red on an error. |
| OUT | The MXL flow that it writes (`NDI RX <n>`, id `wbs-ndi-rx<n>`). Green while audio comes. Below it, `<n> SLIP` in red after a slip (only when there was one). |
| Meter | One micro POD-22 bar for each channel (max. 8), in pairs. |

Without the NDI runtime, each module shows the yellow **NO NDI** alarm, and SEND and RECEIVE do not operate.
Without the Tap, each module shows **NO TAP**.

## Level

| NDI | Analogue | MXL pool |
|---|---|---|
| float 1.0 | +4 dBu | −20 dBFS (0.1) |

- In NDI, float 1.0 is +4 dBu, with 20 dB of headroom above it (the SDK's documented level).
- The MXL pool uses SMPTE RP 155: +4 dBu = −20 dBFS.
- The senders add 20 dB, and the receivers remove 20 dB (`NDI_TO_MXL` = 0.1 in `rust/src/ndi.rs`).
- Thus a −20 dBFS tone in the MXL pool reads +4 dBu in each NDI tool, and comes back at −20 dBFS.

## The receive buffer

A receiver does not write each NDI frame into the ring when it arrives. The network's jitter would then go into the
ring. The receiver writes on the clock, as the AES67 receivers do (NDI.WBSps.ca#2):

- Each frame goes into a buffer (`rust/src/fifo.rs`) when it arrives.
- Each 5 ms, the receiver writes the samples that are due on the TAI media clock from the buffer into the flow. It
  writes at a running cursor (`wbs_mxl::ClockedWriter` in `utils/mxl`, the same rule as `apps/receivers`).
- The buffer fills to its target before it gives audio: the largest frame + 40 ms (`JITTER_S`). Thus it absorbs a
  network delay that swings ±15 ms. Until then, and with no source, the receiver writes silence.

A slip is one of these. `GET /api/ndi` gives the count since RECEIVE as `rx[n].slips`, and the buffer fill as
`rx[n].buffer_ms`:

| Slip | When | What the receiver does |
|---|---|---|
| Underrun | The buffer goes empty while audio comes (the source is slow, or the network stalled) | Writes silence, and fills to its target again |
| Overrun | The buffer goes 100 ms above its target (`HEADROOM_S`; the source is fast) | Drops the oldest samples down to the target |
| Re-anchor | The cursor is more than 100 ms from "now" (the thread stalled) | Goes back to "now" |

A good receiver shows 0 slips. A source whose clock is not locked to the Tap's clock slips from time to time.

## The NDI runtime

This repo holds no file from the NDI SDK. The Tap loads the runtime when it starts (`rust/src/ndi.rs`). It uses only
these calls: the finder, the audio receiver and the audio sender (SDK v5 / v6). Without the runtime, the bucket shows
**NO NDI**, and nothing else changes. While the runtime is not loaded, the Tap tries again each 30 s, and at each
`GET /api/ndi`. A runtime installed while the Tap runs loads without a restart, and the SOURCE list then fills.

The Tap looks for the library in this order. The first library found is used:

| Where | Path |
|---|---|
| Each OS | `WBS_NDI_LIB` (a full path), then `$NDI_RUNTIME_DIR_V6`, then `$NDI_RUNTIME_DIR_V5` |
| Linux | `libndi.so.6`, `libndi.so.5`, `libndi.so` on the loader's path, then `/usr/local/lib/libndi.so.6`, `/usr/local/lib/libndi.so`, `/usr/lib/x86_64-linux-gnu/libndi.so.6`, `/opt/ndi/lib/libndi.so.6`, then `~/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6` |
| macOS | `/usr/local/lib/libndi.dylib`, `/Library/NDI SDK for Apple/lib/macOS/libndi.dylib`, `libndi.dylib` |
| Windows | `Processing.NDI.Lib.x64.dll` (the NDI Tools / runtime installer sets `NDI_RUNTIME_DIR_V6`) |

Get the runtime or the SDK from [ndi.video](https://ndi.video/for-developers/ndi-sdk/). It has its own licence, which
the person who installs it accepts.

The Tap has no setting for an NDI Discovery Server. The finder uses the runtime's own settings. Discovery Server
control from the Tap needs the NDI Advanced SDK, which has a different licence. It is not planned.

On the development machine, the runtime is in `~/NDI SDK for Linux`. A test on 2026-12-12 sent a reference tone on
NDI SEND 1 to NDI RECEIVE 1. The tone came back at the same level (unity gain).

## API

```
GET  /api/ndi   {runtime: {loaded, version, path, error}, sources: [{name, url}], tx: [...], rx: [...], refused}
POST /api/ndi   {"tx": {"n": 1, "enable": true, "src": "<MXL flow id>", "name": "WBS NDI 1"}}
POST /api/ndi   {"rx": {"n": 1, "enable": true, "source": "<NDI source name>"}}
```

`GET` fields:

| Field | Contents |
|---|---|
| `runtime` | `loaded`, `version`, `path` of the library, `error` (the reason when it did not load) |
| `sources` | Each NDI source that the finder hears: `name`, `url` |
| `tx[]` | `n`, `enable`, `name`, `src`, `src_label`, `channels`, `rate`, `connections`, `dbfs[]`, `sending`, `error`, `tally` |
| `rx[]` | `n`, `enable`, `source`, `flow`, `label`, `channels`, `rate`, `connections`, `age_s` (−1: no audio yet), `slips`, `buffer_ms`, `receiving`, `dbfs[]`, `error`, `tally`, `sender` (see [Identity](#identity)) |
| `refused` | The reason when the install profile allows no transmitter, else `null` |

`POST` fields (each POST changes one `tx` or one `rx`, or one of each; the reply is the `GET` reply):

| Field | Values |
|---|---|
| `n` | 1 … 4 |
| `tx.enable`, `rx.enable` | `true` or `false` |
| `tx.src` | An MXL flow id, or `""` for no input |
| `tx.name` | Text, max. 32 characters (`""` gives `WBS NDI <n>`) |
| `rx.source` | An NDI source name, or `""` for no source |

The Tap keeps the settings in `ndi.json` beside its log. The parameters `ndi/tx<n>/enable`, `ndi/tx<n>/src`,
`ndi/rx<n>/enable` and `ndi/rx<n>/source` give the same settings to IS-07, IS-12, Ember+, the API card and LOGIC.

## Tally

NDI carries a tally back from each receiver to its source: PROGRAM (red) and PREVIEW (green).

- `tx[n].tally` `{program, preview}`: what the NDI receivers of transmitter n say (NDI Studio Monitor, a vision
  mixer). The Tap reads it each 500 ms.
- The same values are the Tap's tallies `ndi/tx<n>/program` and `ndi/tx<n>/preview`. NMOS-IS-07 serves each one as an
  IS-07 event source (and SNMP mirrors them).
- `program/<flow id>` is true while a transmitter that sends that flow is on program. When NDI TX n sends a turret's
  voice (`wbs-coms-mic<n>`) and is on program, the M755 TALLY beside that turret lights red (COMS `stn[n].program`).
- `rx[n].tally`: what receiver n sends up to its source. PROGRAM while `wbs-ndi-rx<n>` is routed live (a ROUTER output
  that is on takes it), checked each 2 s. A receiver never sends PREVIEW.

Measured 2026-12-13 on a dry-run Tap: an outside NDI receiver set PROGRAM on NDI TX 1; `tx[0].tally.program` was true
after 0.2 … 0.6 s, and the COMS turret 1 `program` with it. `wbs-ndi-rx1` routed to ROUTER OUT 1: the outside source
saw PROGRAM after 1.1 s, and off 2.0 s after the route was removed.

## Identity

Each transmitter gives each NDI receiver that connects its identity, as NDI connection metadata (three XML elements):

```
<ndi_product long_name="Ward-Beck Audio Tap NDI TX 1 (WBS NDI 1)" short_name="WBS NDI TX 1" manufacturer="Ward-Beck Systems"
             version="<Tap version>" model_name="NDI.WBSps.ca" session="default" serial="<IS-04 device id>"/>
<ndi_capabilities web_control="http://%IP%:8467/#ndi"/>
<wbs_ndi device_id="<IS-04 device id>" tx="1"/>
```

- The IS-04 device id is the id of the Tap's `ndi` module: NMOS IS-12, SNMP and Ember+ give the same id.
- NDI Studio Monitor shows the web control link. The receiver puts the sender's address in place of `%IP%`.
- Each receiver of this Tap keeps the `<wbs_ndi>` identity of its source as `rx[n].sender` `{device_id, tx}`
  (`null` for a sender of another maker, or until it comes). When the id is this Tap's own, the receiver takes our
  own transmitter `tx`, whatever its name: the signal path and the loop guard (COMS.WBSps.ca#2) follow it. With no
  identity, the source name `<THIS MACHINE> (<name>)` decides, as before.

Measured 2026-12-13 with the runtime (test `identity_reaches_a_receiver`): a receiver of our own sender got the
identity 0.9 s after it was made, and the link as `http://127.0.0.1:8467/#ndi`.

## NDI LINE

The NDI key on a COMS coms line (LINE 1 … 4, the M7887 of INTERCOM) puts that line on NDI in one push
(NDI.WBSps.ca#6): NDI TX n sends `wbs-coms-line<n>` with SEND on, NDI RX n is on, and the line's receiver takes
`wbs-ndi-rx<n>`. Pushed again, NDI TX n goes off if it still sends the line. COMS does it with `POST /api/coms`
`{"ndi_line": {"n": 1, "on": true, "source": "<NDI source>"}}`, which posts to `/api/ndi` through the host (no code
of this repository in COMS). A loop (NDI RX n takes our own NDI TX n) is refused and NDI goes back as it was. See
[COMS.WBSps.ca](https://github.com/WardBeckSystems/COMS.WBSps.ca#api).

## Reuse it

- `rust/src/ndi.rs` is the whole binding: `Finder`, `Receiver`, `Sender`, `Tally`. It loads the runtime at run time, so
  a program that uses it builds without the SDK; `rust/examples/use_it.rs` sends a tone with it.
- `Sender::send` takes MXL level and `Receiver::capture` gives MXL level (see [Level](#level)).
- Another module uses the bucket through `/api/ndi`, as the COMS lines do ([NDI LINE](#ndi-line)), not through the crate.

## Files

| File | Job |
|---|---|
| `rust/src/lib.rs` | The bucket's state, `GET`/`POST /api/ndi`, the devices list, the finder and the start |
| `rust/src/tx.rs` | The transmitter threads: an MXL flow out as an NDI source |
| `rust/src/rx.rs` | The receiver threads: an NDI source into the MXL flow `wbs-ndi-rx<n>` |
| `rust/src/store.rs` | The settings in `ndi.json` |
| `rust/src/ndi.rs` | The binding to the NDI runtime (the SDK's C structures, checked by a test), the tally and the metadata calls |
| `rust/src/meta.rs` | Each sender's identity metadata (IS-04 device id, web control link) and its parse |
| `rust/src/tally.rs` | The tallies: `tx[n].tally`, the IS-07 tallies, `program/<flow>`, and the tally that each receiver sends up |
| `rust/src/retry.rs` | The runtime's load: a success stays, a failure tries again after 30 s |
| `rust/src/plugin.rs` | The plugin for the Tap host: the route, the signal path and the parameters |
| `rust/examples/use_it.rs` | An NDI tone source on its own, in some ten lines |
| `rust/build.rs` | Writes the plugin's endpoint catalogue |
| `web/index.ts` | The face: the NDI SEND and NDI RECEIVE modules and their clicks |
| `web/ndi.ts` | The face's state: the poll of `GET /api/ndi` and the `POST`s |
| `web/ndi.css` | The face's styles |
| `module.json` | The cards: the number, the guide and the core code of each face |
| `test/module-test.json` | The checks for `tools/module-test.mjs` (see [TEST.md](TEST.md)) |

The face imports the micro POD-22 meter through the XTM shell (`src/meters/pod22.ts`), not from POD22.WBSps.ca.

## Licence

Licensed under the Apache License 2.0 (see LICENSE and NOTICE). © 2016 Tony Kuzub, contributor and maintainer.

NDI® is a registered trademark of Vizrt NDI AB.
