# NDI: NDI® audio in and out of the MXL pool

Eight Ward-Beck modules that carry audio over NDI, built on the NDI SDK's runtime.
The XTM shows them under **MOIP → NDI**, and the Ward-Beck Audio Tap runs them (`/api/ndi`).

| Module | What it does |
|---|---|
| **NDI SEND 1 … 4** | Each sends one MXL flow as an NDI audio source named `<THIS MACHINE> (<NAME>)`, as wide as the flow and at its rate, planar 32-bit float. SEND is refused while the install profile allows no transmitter. |
| **NDI RECEIVE 1 … 4** | Each joins one NDI source (audio only: no video is asked for) and writes it into the MXL pool as `wbs-ndi-rx<n>` ("NDI RX n"), as wide as the source and at its rate. The flow is always there, silent until audio comes, so the router and the receivers can patch it. |

## Level

NDI's float 1.0 is +4 dBu (20 dB of headroom above it); the MXL pool is SMPTE RP 155, +4 dBu = −20 dBFS. The
senders lift by 20 dB and the receivers drop by 20 dB, so a −20 dBFS tone reads +4 dBu in any NDI tool and back.

## The NDI runtime

Nothing from the NDI SDK is in this repo. The Tap loads the runtime when it starts (`rust/src/ndi.rs`) and binds only
the calls it uses: the finder, the audio receiver and the audio sender (SDK v5 / v6). Without it, the rack shows
**NO NDI** and nothing else changes. Where it looks, first found wins:

| | |
|---|---|
| any | `WBS_NDI_LIB` (a full path), then `$NDI_RUNTIME_DIR_V6` / `$NDI_RUNTIME_DIR_V5` |
| Linux | `libndi.so.6`, `libndi.so.5`, `libndi.so` on the loader's path, `/usr/local/lib`, `~/NDI SDK for Linux/lib/x86_64-linux-gnu` |
| macOS | `/usr/local/lib/libndi.dylib`, `/Library/NDI SDK for Apple/lib/macOS/libndi.dylib` |
| Windows | `Processing.NDI.Lib.x64.dll` (the NDI Tools / runtime installer sets `NDI_RUNTIME_DIR_V6`) |

Get the runtime or SDK from [ndi.video](https://ndi.video/for-developers/ndi-sdk/); it carries its own licence, which
the person installing it accepts.

## Layout

- `web/`: the XTM faces (`index.ts`, the state in `ndi.ts`, `ndi.css`)
- `rust/`: the Tap crate `wbs-ndi`. `ndi.rs` binds the runtime (the SDK's C structures, checked by a test); `lib.rs`
  holds the finder, the senders and the receivers.

## API

```
GET  /api/ndi   {runtime: {loaded, version, path, error}, sources: [{name, url}], tx: [...], rx: [...], refused}
POST /api/ndi   {"tx": {"n": 1, "enable": true, "src": "<MXL flow id>", "name": "WBS NDI 1"}}
POST /api/ndi   {"rx": {"n": 1, "enable": true, "source": "<NDI source name>"}}
```

Kept in `ndi.json` beside the Tap's log.

NDI® is a registered trademark of Vizrt NDI AB. Licensed under the Apache License 2.0 (see LICENSE and NOTICE).
