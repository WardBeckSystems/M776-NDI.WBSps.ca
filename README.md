# M776 NDI: NDI® audio in and out of the MXL pool

<!-- made:blocks -->
## Block diagrams

Solid lines: audio or data. Dotted lines: side chain or control. What each block does: [BLOCKS.md](BLOCKS.md).

### M776 TX NDI Transmitter

```mermaid
flowchart LR
    M776_TX__input{{"INPUT SELECT"}}
    M776_TX__send{{"SEND"}}
    M776_TX__reader["FLOW READER"]
    M776_TX__level[/"PLUS 20 DB"\]
    M776_TX__sender["NDI SENDER"]
    M776_TX__output(["NDI SOURCE"])
    M776_TX__peak>"PEAK METER"]
    M776_TX__tally[["TALLY RETURN"]]
    M776_TX__input --> M776_TX__reader
    M776_TX__send -.-> M776_TX__reader
    M776_TX__reader --> M776_TX__level
    M776_TX__level --> M776_TX__sender
    M776_TX__sender --> M776_TX__output
    M776_TX__reader --> M776_TX__peak
    M776_TX__sender -.-> M776_TX__tally
```

### M776 RX NDI Receiver

```mermaid
flowchart LR
    M776_RX__source{{"SOURCE SELECT"}}
    M776_RX__receive{{"RECEIVE"}}
    M776_RX__ndi(["NDI RECEIVER"])
    M776_RX__level[/"MINUS 20 DB"\]
    M776_RX__buffer["JITTER BUFFER"]
    M776_RX__writer["CLOCKED WRITER"]
    M776_RX__flow(["RECEIVE FLOW"])
    M776_RX__peak>"PEAK METER"]
    M776_RX__latency>"AUDIO LATENCY"]
    M776_RX__tally[["TALLY SEND"]]
    M776_RX__video["VIDEO GATEWAY"]
    M776_RX__source --> M776_RX__ndi
    M776_RX__receive -.-> M776_RX__ndi
    M776_RX__ndi --> M776_RX__level
    M776_RX__level --> M776_RX__buffer
    M776_RX__buffer --> M776_RX__writer
    M776_RX__writer --> M776_RX__flow
    M776_RX__level --> M776_RX__peak
    M776_RX__ndi --> M776_RX__latency
    M776_RX__latency -.-> M776_RX__video
    M776_RX__source -.-> M776_RX__video
    M776_RX__tally -.-> M776_RX__ndi
```

<!-- /made:blocks -->

<!-- made:top -->
| Module | What it does | Live module | Archive document | Core code |
|---|---|---|---|---|
| **M776 NDI Transmitter** | ONE MXL FLOW OUT AS NDI AUDIO | [#ndi](https://xtm.wbsps.ca/#ndi) | new module | [wbs-ndi](https://github.com/WardBeckSystems/M776-NDI.WBSps.ca/tree/main/rust/src) |
| **M776 NDI Receiver** | ONE NDI AUDIO SOURCE INTO MXL | [#ndi](https://xtm.wbsps.ca/#ndi) | new module | [wbs-ndi](https://github.com/WardBeckSystems/M776-NDI.WBSps.ca/tree/main/rust/src) |
<!-- /made:top -->

The M776 is a set of eight Ward-Beck modules that send and receive audio over NDI. The modules use the NDI SDK's
runtime.

- The XTM shows them under **MOIP → NDI**.
- The Ward-Beck Audio Tap runs them (`/api/ndi`, crate `wbs-ndi`).
- The user asked for them (user, 2026-12-12: "in the MOIP i would like to use the NDI SDK to transmit and recieve NDI").

| Module | What it does |
|---|---|
| **M776 NDI OUT 1 … 4** | Sends one MXL flow as an NDI audio source named `<THIS MACHINE> (<NAME>)`. The source has the width and the rate of the flow, in planar 32-bit float. The Tap refuses SEND while the install profile allows no transmitter. |
| **M776 NDI IN 1 … 4** | Joins one NDI source (audio only: it asks for no video; see [Video](#video)). It writes the audio into the MXL pool as `wbs-ndi-rx<n>` ("NDI RX n"), with the width and the rate of the source. The flow is always there (silence until audio comes), so that the router and the receivers can patch it. |

## Manual

<!-- made:manual -->
The same manual is in the console: put the pointer on the module and press **?**.

### M776 NDI Transmitter

#### What it is for

The NDI Transmitter puts a sound flow on the network as an NDI source. NDI (a network standard for video and sound) lets a video switcher or a computer take the sound by its name.

#### How it works

You pick a flow and give it a name. The Audio Tap sends it to every NDI receiver that asks. There are four transmitters. A pick at INPUT also turns SEND on. The program NDI runtime must be on this computer.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **NAME** | Shows the name on the network, 32 characters at most. It starts at WBS NDI and the number. Click it to write a name. |
| 2 | **INPUT** | Shows the flow that goes out. Click it to pick a flow. The flows of the NDI receivers are not in the list. |
| 3 | **Lamp** | Is green while the module sends and red when there is a fault. |
| 4 | **SEND** | Turns the transmitter on or off. |
| 5 | **Level bars** | Show the level of up to 8 channels. |
| 6 | **TAKEN BY** | Counts the receivers that take the source, for example 2 RX. It shows OFF when the module does not send. |

#### How to send the program to a video switcher

1. Click NAME and write a name that the video operator knows.
2. Click INPUT and pick the program flow.
3. Make sure that SEND is lit.
4. Tell the video operator the name.
5. Wait until TAKEN BY shows 1 RX.

**Result:** The switcher has the sound and the lamp is green.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The screen shows NO NDI and SEND does not work. | The NDI runtime is not on this computer. | Install the NDI runtime on this computer. |
| The lamp is green, but TAKEN BY shows no receiver. | No machine took the source yet, or it is on another network. | Look for the name on the other machine and make sure that both are on one network. |
| The source is there, but the sound is silent. | The picked flow has no sound. | Look at the bars and pick another flow at INPUT. |
| A screen shows NO TAP. | The Audio Tap does not run on this computer. | Start the Ward-Beck Audio Tap. |

#### Good to know

- NDI is a trademark of Vizrt NDI AB.

### M776 NDI Receiver

#### What it is for

The NDI Receiver takes the sound of an NDI source from the network and makes it a flow for the console. It can also ask a gateway for the picture.

#### How it works

The module lists the NDI sources that it finds on the network. A pick at SOURCE also turns RECEIVE on. The sound goes to a flow that is always there, so the router can use it before the source starts. Until sound comes, that flow is silent. There are four receivers. This module itself takes the sound only.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **SOURCE** | Shows the NDI source. Click it to pick another. NOT HEARD marks a source that is no longer on the network. |
| 2 | **Lamp** | Is green while sound comes in and red when there is a fault. |
| 3 | **RECEIVE** | Turns the receiver on or off. |
| 4 | **VIDEO** | On the face when the Audio Tap runs. Asks the video gateway for the picture of the source. The video lamp beside it is green when the picture comes. |
| 5 | **Video screen** | On the face when the Audio Tap runs. Shows the state of the video, for example VID OFF. Click it to type the address of the video gateway. |
| 6 | **Level bars** | Show the level of the received channels. |
| 7 | **OUT** | Shows the flow NDI RX and its number. It is green with sound. SLIP counts the times that the sound came too late. |

#### How to take the sound of a camera

1. Click SOURCE.
2. Pick the camera by its name.
3. Make sure that RECEIVE is lit.
4. Look at the bars.
5. Pick NDI RX with the number of this module in the router or on a channel.

**Result:** OUT is green and the console has the sound of the camera.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The camera is not in the list. | It is on another network, or its NDI is off. | Put both on one network and turn on NDI in the camera. |
| The video screen shows NO GTWY. | The address of the video gateway is not correct, or the gateway does not run. | Click the screen and type the address again. |
| OUT shows a rising SLIP count. | The network delivers the sound too late. | Use a cable in place of a wireless network. |
| A screen shows NO TAP. | The Audio Tap does not run on this computer. | Start the Ward-Beck Audio Tap. |

#### Good to know

- NDI is a trademark of Vizrt NDI AB.
<!-- /made:manual -->

## Front

<!-- made:front -->
<img src="docs/front.png" alt="The front of the M776 NDI Transmitter" height="420">
<img src="docs/front-m776-ndi-in.png" alt="The front of the M776 NDI Receiver" height="420">
<!-- /made:front -->

## In its bucket

<!-- made:bucket -->
<img src="docs/bucket.png" alt="The whole bucket: NDI in the XTM" width="100%">
<!-- /made:bucket -->

## Its board

<!-- made:board -->
Hold the model number M776 for 0.6 s: the board opens.

<img src="docs/pcb.png" alt="The board: IN, GUIDE, CIRCUIT, SETTINGS, OUT" width="100%">
<!-- /made:board -->

## How to use

<!-- made:use -->
Open the XTM at [#ndi](https://xtm.wbsps.ca/#ndi). The [Ward-Beck Audio Tap](https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap) must run on the same computer.

The steps of each job are in the [Manual](#manual).
<!-- /made:use -->

## Controls

NDI OUT (a transmitter):

| Control | What it does |
|---|---|
| NAME | Yellow screen: the name on the network (max. 32 characters). Click it to type a name. An empty name gives `WBS NDI <n>`. |
| INPUT | The MXL flow that it sends. Green while it sends. Click it to see the list of flows. The list has no `wbs-ndi-rx<n>` flows, because they make a loop. The Tap also refuses a flow that an NDI RX taking this same transmitter feeds (COMS#2). A pick turns SEND on. |
| SEND | Turns the NDI source on and off. The lamp is green while it sends and red on an error. |
| TAKEN BY | The number of NDI receivers that take the source (`<n> RX`), or `OFF`. |
| Meter | One micro POD-22 bar for each channel (max. 8), in pairs. |

NDI IN (a receiver):

| Control | What it does |
|---|---|
| SOURCE | The NDI source that it takes. Click it to see each source that the finder hears. A source that is not heard shows `(NOT HEARD)`. A pick turns RECEIVE on; `NO SOURCE` turns it off. |
| RECEIVE | Joins the source and lets it go. The lamp is green while audio comes (a frame in the last 1 s) and red on an error. |
| OUT | The MXL flow that it writes (`NDI RX <n>`, id `wbs-ndi-rx<n>`). Green while audio comes. Below it, `<n> SLIP` in red after a slip (only when there was one). |
| VIDEO | Takes the video of SOURCE into MXL through the [video gateway](#video). Its lamp is green while pictures come (a new frame in the last 1 s) and red on an error. |
| Video screen | `<n> LN` (the height of the picture), `VID OFF`, `NO VIDEO`, `NO RECV` (RECEIVE is off) or `NO GTWY` (no gateway answers). Click it to type the gateway's address. |
| Meter | One micro POD-22 bar for each channel (max. 8), in pairs. |

## Video

The M776 itself receives audio only. The video of a source is taken by an outside program, the **video gateway**:
[lm-mxl-ndi](https://github.com/livemotionch/mxl-ndi) (MIT), which writes a `video/v210` flow into the MXL domain.
The Tap only controls it over HTTP; none of its code is in the Tap. It is not part of the Tap's installer.

1. Build and start lm-mxl-ndi as its read-me says, with `NDI_CHANNELS_JSON='[]'` (channel mode, so that the Tap can
   make the inputs) and `WEB_PORT=8240` (its default, 8210, is the port of the X763 intercom bridge).
2. On NDI IN, pick SOURCE and push VIDEO. The Tap makes the gateway's input `wbs-ndi-rx<n>` (`NDI RX <n>`).

| Function | What happens |
|---|---|
| Pick | While VIDEO and RECEIVE are on, the gateway takes the same source as the audio. Else its input is off (black), so a patched video flow stays. |
| Video lamp | Lit while the gateway's count of frames from the source went up in the last second. |
| Alignment | The audio stays as it is. Both paths are timed from the sender's timestamps; when the audio path is slower, the gateway delays the video by the difference (20 ms steps, at most 1000 ms, at most one change each 10 s). |
| Tally | The receiver sends PROGRAM or PREVIEW to the source also for its picture: the tally store holds `program/<video flow>` or `preview/<video flow>`, or the VISION MIXER has a source named `NDI RX <n>` on that bus. |
| TEST | Shown with a Tap that has it. While the key is held, the receiver sends PROGRAM to its source, to prove that the source sees its tally. The real tally is back when you let go. The page repeats the hold each second; the Tap ends the test by itself 3 seconds after the last repeat, so a closed page cannot leave a tally on. `POST /api/ndi {"test": {"rx": 1, "on": true, "holder": "window-7c1f"}}`; `rx[n].test` in `GET`. |

`GET /api/ndi` gives `rx[n].video {enable, present, flow, width, height, delay_milliseconds, error}` and
`video_gateway {url, error}`. `POST /api/ndi` takes `{"rx": {"n": 1, "video": true}}` and
`{"video_gateway": "http://127.0.0.1:8240"}`. The address is kept in `ndi.json`.

### NDI control tools

Each NDI IN is advertised on the **NDI Discovery Server**, so that an NDI control tool can see it and connect it to a
source. This needs:

- NDI runtime 6.2 or newer on the Tap's computer.
- A discovery server, set in the NDI configuration of the Tap's computer (NDI Access Manager, or `ndi-config.v1.json`:
  `{"ndi": {"networks": {"discovery": "<address>"}}}`). Restart the Tap after you change it.

`GET /api/ndi` → `.rx[n].advertised` is true when the receiver is listed. A source that a tool connects goes into
SOURCE and turns RECEIVE on. A disconnect from the tool gives `NO SOURCE`. Anyone who can reach the discovery server
can switch the receivers; without a discovery server nothing is advertised.

The receiver advertiser is part of the standard NDI SDK (NDI's documentation,
[NDI Recv Discovery, Monitor, and Control](https://docs.ndi.video/all/developing-with-ndi/sdk/ndi-recv-discovery-monitor-and-control)).

Without the NDI runtime, each module shows the yellow **NO NDI** alarm, and SEND and RECEIVE do not operate.
Without the Tap, each module shows **NO TAP**.

## Ins and outs

<!-- made:io -->
| Module |  | Flow | Channels | Rate |
|---|---|---|---|---|
| M776 | in | the audio that you pick on the face | – | – |
| M776 | out | `wbs-ndi-rx1`, `wbs-ndi-rx2`, `wbs-ndi-rx3`, `wbs-ndi-rx4` | 2 | 48000 Hz |

Control by a protocol: each line of [Parameters](#parameters) has the same path in NMOS IS-12, NMOS IS-07 (a tally), Ember+ and SMPTE ST 2138. By RPC, `ndi/tx1/enable` is `GetNdiTx1Enable` and `SetNdiTx1Enable`; by OSC, the address `/ndi/tx1/enable`.
<!-- /made:io -->

## API

<!-- made:api -->
The Tap answers on `http://localhost:8467`. The answers below are from a Tap with no settings, cut where "…" stands. Send a body with `curl -s localhost:8467/<route> -d '<body>'`.

**`GET /api/ndi`**

```json
{
  "runtime": {
    "loaded": false,
    "version": "",
    "path": "",
    "error": "NDI runtime not installed (install the NDI Tools / runtime,  …"
  },
  "sources": [],
  "tx": [
    { "n": 1, "enable": false, "name": "WBS NDI 1", "src": "", "src_label": "", "…": "7 more keys" },
    "… 3 more"
  ],
  "rx": [
    {
      "n": 1,
      "enable": false,
      "source": "",
      "flow": "wbs-ndi-rx1",
      "label": "NDI RX 1",
      "…": "11 more keys"
    },
    "… 3 more"
  ],
  "refused": null
}
```

**`POST /api/ndi`**. The answer is the new state, as `GET` gives it.

```jsonc
{"tx":{"n":1,"enable":false}}
{"rx":{"n":1,"enable":false}}
```
<!-- /made:api -->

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
| `rx[]` | `n`, `enable`, `source`, `flow`, `label`, `channels`, `rate`, `connections`, `age_s` (−1: no audio yet), `slips`, `buffer_ms`, `receiving`, `dbfs[]`, `error`, `tally`, `sender` (see [Identity](#identity)), `advertised` (see [NDI control tools](#ndi-control-tools)) |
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

## Parameters

<!-- made:params -->
| Path | Label | Kind | Range | Unit | Step |  |
|---|---|---|---|---|---|---|
| `ndi/tx<n>/enable`, n = 1 … 4 | NDI TX 1 · SEND | bool | true, false | – | – | get, set |
| `ndi/tx<n>/src`, n = 1 … 4 | NDI TX 1 · INPUT | text | – | – | – | get, set |
| `ndi/rx<n>/enable`, n = 1 … 4 | NDI RX 1 · RECEIVE | bool | true, false | – | – | get, set |
| `ndi/rx<n>/source`, n = 1 … 4 | NDI RX 1 · SOURCE | text | – | – | – | get, set |

All of them, with their values now: `GET /api/params`.
<!-- /made:params -->

## Hooks and handles

<!-- made:hooks -->
### DSP and engine

Crate [`wbs-ndi`](https://github.com/WardBeckSystems/M776-NDI.WBSps.ca/tree/main/rust/src)

<details>
<summary>45 public items</summary>

| Public item | What it does |
|---|---|
| `type Instance = *mut c_void` (`ndi`) | An instance handle that the SDK gives (a finder, a receiver or a sender). |
| `struct Source` (`ndi`) | NDIlib_source_t: the name and the address of one NDI source. |
| `struct FindCreate` (`ndi`) | NDIlib_find_create_t: the settings of a finder. |
| `struct ReceiveCreateV3` (`ndi`) | NDIlib_recv_create_v3_t: the settings of a receiver. |
| `struct SendCreate` (`ndi`) | NDIlib_send_create_t: the settings of a sender. |
| `struct AudioFrameV3` (`ndi`) | NDIlib_audio_frame_v3_t: one frame of audio. |
| `struct MetadataFrame` (`ndi`) | NDIlib_metadata_frame_t: one XML (eXtensible Markup Language) text. |
| `struct Tally` (`ndi`) | NDIlib_tally_t: the tally of a source: on program (red), on preview (green). |
| `const FOURCC_FLTP: u32 = (b'F' as u32) \| (b'L' as u32) << 8 \| (b'T' as u32) <<  …` (`ndi`) | NDI_LIB_FOURCC('F','L','T','p'): planar 32-bit float. |
| `const NDI_TO_MXL: f32 = 0.1` (`ndi`) | The gain from an NDI sample to an MXL (Media eXchange Layer) sample: 0.1 (−20 decibels). |
| `const BANDWIDTH_AUDIO_ONLY: i32 = 10` (`ndi`) | NDIlib_recv_bandwidth_audio_only. |
| `const COLOR_FASTEST: i32 = 100` (`ndi`) | NDIlib_recv_color_format_fastest. |
| `const TIMECODE_SYNTHESIZE: i64 = i64::MAX` (`ndi`) | NDIlib_send_timecode_synthesize. |
| `const FRAME_AUDIO: i32 = 2` (`ndi`) | NDIlib_frame_type_audio. |
| `const FRAME_METADATA: i32 = 3` (`ndi`) | NDIlib_frame_type_metadata. |
| `const FRAME_ERROR: i32 = 4` (`ndi`) | NDIlib_frame_type_error. |
| `struct Ndi` (`ndi`) | The loaded runtime: its path and the SDK calls that this crate uses, found once. |
| `fn version(&self) -> String` (`ndi`, `Ndi`) | Gives the version text of the runtime ("" when the SDK gives none). |
| `fn runtime() -> Result<&'static Ndi, String>` (`ndi`) | Gives the runtime. |
| `fn load(force: bool) -> Result<&'static Ndi, String>` (`ndi`) | Gives the runtime, as `runtime` does. |
| `struct Finder(Instance)` (`ndi`) | A finder of each NDI source on the network, and of this machine's own sources. |
| `fn new() -> Option<Finder>` (`ndi`, `Finder`) | Makes a finder (None: no runtime, or the SDK refused). |
| `fn sources(&self) -> Vec<(String, String)>` (`ndi`, `Finder`) | Gives (name, address) of each source that the finder hears now. |
| `struct Receiver(Instance)` (`ndi`) | A receiver of one NDI source, audio only. |
| `struct Lost` (`ndi`) | The error when the receiver's connection fails. |
| `struct Audio` (`ndi`) | One captured audio frame: the rate in hertz and the planar channels at MXL level. |
| `enum Frame` (`ndi`) | One captured frame: audio, or the XML text of a metadata frame. |
| `fn new(source: &str, name: &str) -> Option<Receiver>` (`ndi`, `Receiver`) | Makes a receiver of the source `source`, seen on the network as `name` (None: no runtime, or the SDK refused). |
| `fn capture(&self, timeout_milliseconds: u32, audio: &mut Audio) -> Result<Option<Frame>, Lost>` (`ndi`, `Receiver`) | Waits up to `timeout_milliseconds` for audio or metadata. |
| `fn connections(&self) -> i32` (`ndi`, `Receiver`) | Gives the number of connections of the receiver. |
| `fn set_tally(&self, tally: Tally) -> bool` (`ndi`, `Receiver`) | Sends the tally `tally` upstream, to the source. |
| `struct Sender(Instance)` (`ndi`) | An audio sender, seen on the network as "&lt;THIS MACHINE> (&lt;name>)". |
| `fn new(name: &str) -> Option<Sender>` (`ndi`, `Sender`) | Makes a sender named `name` (None: no runtime, or the SDK refused). |
| `fn send(&self, rate: u32, channels: &[Vec<f32>])` (`ndi`, `Sender`) | Sends planar channels (MXL level) at `rate` hertz. |
| `fn add_connection_metadata(&self, xml: &str)` (`ndi`, `Sender`) | Adds one XML element to the metadata that the SDK sends to each receiver when it connects. |
| `fn connections(&self) -> i32` (`ndi`, `Sender`) | Gives the number of NDI receivers that take this sender. |
| `fn tally(&self) -> Tally` (`ndi`, `Sender`) | Gives the tally that the receivers of this sender send now (program, preview). |
| `fn plug()` | Connects NDI to the host: the plugin, the signal path and the parameters. |
| `const SLOTS: usize = 4` | The number of transmitters, and the number of receivers, in the bucket. |
| `fn receiver_flow_id(number: usize) -> String` | Gives the MXL flow id of receiver `number` (1 … 4): "wbs-ndi-rx&lt;n>". |
| `fn status() -> Value` | Gives the whole bucket as JSON (the reply to GET /api/ndi). |
| `fn devices() -> Vec<wbs_plugin::Device>` | Gives each transmitter and each receiver as a device (for GET /api/plugins). |
| `fn would_start(body: &Map<String, Value>) -> bool` | Tells if this POST turns a transmitter on. |
| `fn post(body: &Map<String, Value>) -> Result<Value, String>` | Applies one POST /api/ndi, saves the settings and gives the bucket (as `status`). |
| `fn start()` | Starts the bucket as it was saved. |

</details>

### Face

| Export | File | What it is |
|---|---|---|
| `class NdiView` | [web/index.ts](web/index.ts) | The view of the NDI bucket: it draws the modules, moves the meters and handles the clicks. |
| `const fresh` | [web/ndi.ts](web/ndi.ts) | Gives an empty bucket: all off, default names, no levels. |
| `const ndi` | [web/ndi.ts](web/ndi.ts) | The one NDI state of the XTM. |

`data-*` handles (the code looks for them): `data-ndi-bars`, `data-ndi-name`, `data-ndi-receive`, `data-ndi-rx`, `data-ndi-send`, `data-ndi-source`, `data-ndi-src`, `data-ndi-tx`.

`data-*` marks (the face writes them; the XTM's shell or CSS reads them): `data-meter-ch`, `data-title`.
<!-- /made:hooks -->

## Build with it

<!-- made:build -->
The crate `wbs-ndi` is a member of the workspace of the [Ward-Beck Audio Tap](https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap), where this repo is `modules/NDI.WBSps.ca`. It builds there, not alone. Another crate of the workspace uses it with:

```toml
[dependencies]
wbs-ndi = { path = "../../NDI.WBSps.ca/rust" }
```

The example [rust/examples/use_it.rs](rust/examples/use_it.rs):

```rust
//! An NDI (Network Device Interface) audio source of the M776 on its own: a 1 kHz tone at −20 dBFS (+4 dBu) for 10 s,
//! named "MY TONE".
//! Run it in the Audio Tap: `cargo run -p wbs-ndi --example use_it`. It needs the NDI runtime.
use wbs_ndi::ndi::{runtime, Sender};

fn main() -> Result<(), String> {
    println!("{}", runtime()?.version()); // the reason when the runtime is not installed
    let transmitter = Sender::new("MY TONE").ok_or("NDI refused the sender")?;
    let block: Vec<f32> = (0..480).map(|sample_index| 0.1 * (std::f32::consts::TAU * sample_index as f32 / 48.0).sin()).collect();
    for _ in 0..1000 {
        // one vector for each channel, at MXL (Media eXchange Layer) level
        transmitter.send(48_000, &[block.clone(), block.clone()]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    println!("{} receivers took it", transmitter.connections());
    Ok(())
}
```

Build and test:

```sh
git clone --recurse-submodules https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap && cd Ward-Beck-Audio-Tap
cargo test -p wbs-ndi
cargo run -p wbs-ndi --example use_it

# the face, in the XTM
git clone --recurse-submodules https://github.com/WardBeckSystems/XTM.WBSps.ca && cd XTM.WBSps.ca
npm install && npx vite
```
<!-- /made:build -->

## Reuse it

<!-- made:reuse -->
- **As a Tap plugin**: `wbs-ndi` plugs into the Audio Tap. Put it in the dependencies of `host/`; the host finds its `plug()`. Leave it out, and the Tap runs without it.
- **As a face**: the XTM mounts this repo as `NDI.WBSps.ca/`. The face imports the parts that it shares (the module shell, the dot screens) from the `src/` of the XTM, so it runs inside the XTM or a page with that folder. The XTM uses it so (`src/app.ts`):

  ```ts
  mountLazy(ndiStageElement, () => import('../NDI.WBSps.ca/web'), (loaded, element) => new loaded.NdiView(element).build());
  ```
- **Licence**: Apache 2.0 ([LICENSE](LICENSE), [NOTICE](NOTICE)). Keep the notices. Ward-Beck Systems is a trademark; the licence does not cover the name.
<!-- /made:reuse -->

- `rust/src/ndi.rs` is the whole binding: `Finder`, `Receiver`, `Sender`, `Tally`. It loads the runtime at run time, so
  a program that uses it builds without the SDK; `rust/examples/use_it.rs` sends a tone with it.
- `Sender::send` takes MXL level and `Receiver::capture` gives MXL level (see [Level](#level)).
- Another module uses the bucket through `/api/ndi`, as the COMS lines do ([NDI LINE](#ndi-line)), not through the crate.

## Test

<!-- made:test -->
The tests and the procedure by hand: [TEST.md](TEST.md). From the XTM's folder:

```sh
node tools/module-test.mjs NDI.WBSps.ca
```
<!-- /made:test -->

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
NDI OUT 1 to NDI IN 1. The tone came back at the same level (unity gain).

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
[COMS.WBSps.ca](https://github.com/WardBeckSystems/M451-COMS.WBSps.ca#api).

## Install

The plugin is part of the Ward-Beck Audio Tap. To install the Tap, obey its
[Quick Start](https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap#-quick-start).
The full Tap includes this plugin. Install the NDI runtime also (see [The NDI runtime](#the-ndi-runtime)).

To use a change, commit it here, move the submodule pointer `modules/NDI.WBSps.ca` in the Tap, and build the Tap
(`linux/install.sh` on Linux).

The face is part of the XTM. At [xtm.wbsps.ca](https://xtm.wbsps.ca) you install nothing.
To make a local build, run these commands in a clone of the XTM with its submodules:

```sh
npm install
npm run build
npm run preview
```

To publish a change:

1. Commit the change in this repository.
2. Move the submodule pointer in the XTM.
3. The owner of the site runs `deploy.sh` in the XTM.

## MIDI 2.0

MIDI (Musical Instrument Digital Interface) 2.0 profile: [midi/README.md](midi/README.md) and
[midi/profile.json](midi/profile.json). The profile is a **draft**. It is not registered with the MIDI Association.
It lists 16 parameters: `enable` and `src` of each transmitter, `enable` and `source` of each receiver. The bucket is
MOIP (`7D 00 00 10 01`).
`tools/midi2_profiles.py` in the WBSps.ca workspace writes the two files. Do not edit them by hand.

## Files

| File | Job |
|---|---|
| `rust/src/lib.rs` | The bucket's state, `GET`/`POST /api/ndi`, the devices list, the finder and the start |
| `rust/src/transmitters.rs` | The transmitter threads: an MXL flow out as an NDI source |
| `rust/src/receivers.rs` | The receiver threads: an NDI source into the MXL flow `wbs-ndi-rx<n>` |
| `rust/src/video.rs` | The control of the outside video gateway: the video of each receiver, its lamp and its delay |
| `rust/src/store.rs` | The settings in `ndi.json` |
| `rust/src/ndi.rs` | The binding to the NDI runtime (the SDK's C structures, checked by a test), the tally and the metadata calls |
| `rust/src/meta.rs` | Each sender's identity metadata (IS-04 device id, web control link) and its parse |
| `rust/src/tally.rs` | The tallies: `tx[n].tally`, the IS-07 tallies, `program/<flow>`, and the tally that each receiver sends up |
| `rust/src/retry.rs` | The runtime's load: a success stays, a failure tries again after 30 s |
| `rust/src/plugin.rs` | The plugin for the Tap host: the route, the signal path and the parameters |
| `rust/examples/use_it.rs` | An NDI tone source on its own, in some ten lines |
| `rust/build.rs` | Writes the plugin's endpoint catalogue |
| `web/index.ts` | The face: the NDI OUT and NDI IN modules and their clicks |
| `web/ndi.ts` | The face's state: the poll of `GET /api/ndi` and the `POST`s |
| `web/ndi.css` | The face's styles |
| `module.json` | The cards: the number, the guide and the core code of each face |
| `test/module-test.json` | The checks for `tools/module-test.mjs` (see [TEST.md](TEST.md)) |

The face imports the micro POD-22 meter through the XTM shell (`src/meters/pod22.ts`), not from POD22.WBSps.ca.

## Test this repository alone

A clone of this repository is enough: the shared crates come from git. On Linux, first install `libasound2-dev libudev-dev pkg-config`.

```sh
cargo test --locked --manifest-path rust/Cargo.toml
```

## Licence

Licensed under the Apache License 2.0 (see LICENSE and NOTICE). © 2016 Tony Kuzub, contributor and maintainer.

NDI® is a registered trademark of Vizrt NDI AB.
