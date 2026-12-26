# Test: M776 NDI

## Automated test

From a clone of this repository alone: `node test/run.mjs` (it fetches the shell that
[module-interface.json](module-interface.json) names and writes `test/results/`; the guide is "Test a module" in the XTM's
[docs/SDK.md](https://github.com/WardBeckSystems/XTM.WBSps.ca/blob/main/docs/SDK.md#test-a-module)).

Run this command in the XTM ([XTM.WBSps.ca](https://github.com/WardBeckSystems/XTM.WBSps.ca)):

```sh
node tools/module-test.mjs NDI.WBSps.ca
```

The command uses [test/module-test.json](test/module-test.json). It checks these items:

| Check | What it checks |
|---|---|
| `cargo test -p wbs-ndi` | The sizes and offsets of the SDK's C structures. The planar read of each channel, and the level change (NDI 1.0 = MXL 0.1). A frame with a bad channel stride or a data pointer that is not aligned is refused. The slot numbers 1 … 4 of a POST. The devices list (4 transmitters, 4 receivers). The 4 parameters of each slot. The receive buffer: 5 ms frames whose network delay swings ±15 ms go into the ring without a gap or a slip; an underrun and an overrun each count one slip (`fifo.rs`). The tally: its JSON shape, PROGRAM of a TX sets `ndi/tx<n>/program` and `program/<flow>` (and both go off), a receiver is routed live only when a ROUTER output that is on reads it (`tally.rs`). The identity (`meta.rs`): the XML elements, an escaped name, the parse; a receiver takes our own transmitter by its IS-04 device id before its name (`plugin.rs`). The video (`video.rs`), against a mock gateway: the channel is made with SOURCE, new frames light the lamp, the video is delayed to the audio, VIDEO off disables the channel; the delay's steps; the gateway's address. The settings file: a save that stops halfway leaves the old `ndi.json` whole, and a file that cannot be read gives a reason for the log (`store.rs`). With the runtime in `~/NDI SDK for Linux`: a receiver of our own sender sends PROGRAM and the sender reads it (approx. 1 s); a receiver of our own sender gets its identity and its web control link (approx. 1 s). |
| The XTM, headless, on MOIP → NDI | 8 modules, each with the number M776: 4 `.ndi-tx` and 4 `.ndi-rx` |
| The same view with a mock `GET /api/ndi` (no Tap) | The video screens read `1080 LN`, `NO VIDEO`, `NO RECV` and `VID OFF`; one video lamp is lit; three VIDEO keys are pressed |
| `GET /api/ndi` (only when the Tap answers) | The keys `runtime`, `sources`, `tx`, `rx` |

These checks need no NDI runtime.

### The video gateway

With a running lm-mxl-ndi (channel mode, see [README.md](README.md#video)), the NDI runtime and an NDI source on the
network, run this command in the Tap:

```sh
WBS_NDI_GATEWAY=http://127.0.0.1:8240 WBS_NDI_SOURCE="<MACHINE> (<NAME>)" cargo test -p wbs-ndi real_gateway -- --ignored --nocapture
```

It makes the gateway's input, waits for frames (the video lamp), and turns it off again. Last run: 2026-12-25 with
lm-mxl-ndi 0.6.0, its `ndi-testsrc` at 1280×720 on the same machine: the lamp lit and the gateway took a 40 ms delay.
The face was not tried against a running Tap, and the tally was not seen at an outside source.

## Test by hand

You need the NDI runtime (see [README.md](README.md#the-ndi-runtime)).

1. Open MOIP → NDI. Make sure that no module shows the **NO NDI** alarm. `GET /api/ndi` → `.runtime.version`
   shows the runtime's version.
2. On NDI OUT 1, click INPUT and pick a tone flow. Make sure that SEND comes on, the lamp is green and the bars move.
3. On NDI IN 1, click SOURCE. Make sure that `<THIS MACHINE> (WBS NDI 1)` is in the list. Pick it.
4. Make sure that RECEIVE comes on, the lamp is green, and the bars show the same level as NDI OUT 1 (unity gain).
   NDI OUT 1 shows `1 RX`.
5. Open ROUTING. Make sure that `NDI RX 1` (`wbs-ndi-rx1`) is a source. Patch it to a monitor and listen to the tone.
6. On another machine, open NDI Studio Monitor or another NDI receiver. Make sure that it gets
   `<THIS MACHINE> (WBS NDI 1)`. A −20 dBFS tone reads +4 dBu.
7. Runtime installed later: start the Tap with `WBS_NDI_LIB=/nonexistent` and the runtime renamed or removed.
   `GET /api/ndi` gives `.runtime.loaded` false. Put the runtime back. The next `GET /api/ndi` gives
   `.runtime.loaded` true, and within 35 s `.sources` fills. No restart.
8. Tally to a transmitter: NDI OUT 1 sends `wbs-coms-mic1`. In NDI Studio Monitor on another machine, show
   `<THIS MACHINE> (WBS NDI 1)` and put it on program. `GET /api/ndi` → `.tx[0].tally.program` is true, the
   NMOS-IS-07 test tool sees the event on `ndi/tx1/program`, and the M755 beside turret 1 (INTERCOM) lights red.
9. Tally from a receiver: NDI IN 1 takes an outside NDI source (Studio Monitor shows its tally). Route
   `wbs-ndi-rx1` to a ROUTER output. Within 2 s `.rx[0].tally.program` is true and the source shows PROGRAM.
10. Receive buffer: with NDI IN 1 on the tone of step 3, open MXL Explorer on `wbs-ndi-rx1`. Make sure that the
   tone has no clicks, and that `GET /api/ndi` → `.rx[0].slips` stays 0 for 5 min (`.rx[0].buffer_ms` 40 … 140).
11. Identity: in NDI Studio Monitor on another machine, show `<THIS MACHINE> (WBS NDI 1)`. Make sure that its menu
   gives the web control link, and that the link opens MOIP → NDI of this Tap. On this Tap, NDI IN 1 on
   `<THIS MACHINE> (WBS NDI 1)`: `GET /api/ndi` → `.rx[0].sender` is `{device_id: <the IS-12 id of ndi>, tx: 1}`.

12. Control tools: set a discovery server in the NDI configuration (`ndi-discovery-server` is in the SDK's `bin`
    folder) and restart the Tap. Each `.rx[n].advertised` is true. In an NDI control tool (or the SDK's examples
    `NDIlib_Recv_Listener` and `NDIlib_Recv_Listener_Advanced`), make sure that `WBS NDI RX 1 … 4` are listed. Connect
    one to a source: NDI IN shows the source and RECEIVE comes on. Disconnect it: NDI IN shows `NO SOURCE`.

Last test by hand: 2026-12-12, with the runtime in `~/NDI SDK for Linux`. A reference tone on NDI OUT 1 came back
on NDI IN 1 at the same level.

## Test this repository alone

A clone of this repository is enough: the shared crates come from git. On Linux, first install `libasound2-dev libudev-dev pkg-config`.

```sh
cargo test --locked --manifest-path rust/Cargo.toml
```
