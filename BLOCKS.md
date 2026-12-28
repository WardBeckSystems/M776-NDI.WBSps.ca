# Block diagrams: NDI.WBSps.ca

Written from `blocks.json` by `tools/block_diagrams.py`; do not edit by hand. Solid lines: audio or data. Dotted lines: side chain or control.

## M776 TX NDI Transmitter

Read from: [rust/src/transmitters.rs](rust/src/transmitters.rs), [rust/src/receivers.rs](rust/src/receivers.rs), [rust/src/ndi.rs](rust/src/ndi.rs), [rust/src/fifo.rs](rust/src/fifo.rs), [rust/src/tally.rs](rust/src/tally.rs), [rust/src/video.rs](rust/src/video.rs), [rust/src/lib.rs](rust/src/lib.rs), [rust/src/plugin.rs](rust/src/plugin.rs)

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

| Block | Role | What it does | Parameters |
|---|---|---|---|
| INPUT SELECT | switch | one of 4 transmitters takes one MXL flow; refused when an NDI RX would feed it back | `ndi/tx1/src` `ndi/tx2/src` `ndi/tx3/src` `ndi/tx4/src` |
| SEND | switch | the worker runs only while SEND is on, a flow is set and transmitting is allowed | `ndi/tx1/enable` `ndi/tx2/enable` `ndi/tx3/enable` `ndi/tx4/enable` |
| FLOW READER | processor | reads from the live edge, sleeping 2 ms when empty | – |
| PLUS 20 DB | gain | divided by 0.1: +4 dBu stays +4 dBu (MXL -20 dBFS is NDI float 1.0) | – |
| NDI SENDER | processor | planar 32 bit float at the flow's own rate and channels | – |
| NDI SOURCE | output | default name WBS NDI 1 to 4 | – |
| PEAK METER | meter | peak of each channel as read | – |
| TALLY RETURN | control | program and preview from the receivers, read every 500 ms into the Tap's tally | – |

## M776 RX NDI Receiver

Read from: [rust/src/transmitters.rs](rust/src/transmitters.rs), [rust/src/receivers.rs](rust/src/receivers.rs), [rust/src/ndi.rs](rust/src/ndi.rs), [rust/src/fifo.rs](rust/src/fifo.rs), [rust/src/tally.rs](rust/src/tally.rs), [rust/src/video.rs](rust/src/video.rs), [rust/src/lib.rs](rust/src/lib.rs), [rust/src/plugin.rs](rust/src/plugin.rs)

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

| Block | Role | What it does | Parameters |
|---|---|---|---|
| SOURCE SELECT | switch | the NDI source name for one of 4 receivers; a control tool can set it over NDI | `ndi/rx1/source` `ndi/rx2/source` `ndi/rx3/source` `ndi/rx4/source` |
| RECEIVE | switch | off disconnects, so the flow gets silence | `ndi/rx1/enable` `ndi/rx2/enable` `ndi/rx3/enable` `ndi/rx4/enable` |
| NDI RECEIVER | input | captures audio frames with a 5 ms wait | – |
| MINUS 20 DB | gain | times 0.1: NDI +4 dBu reference to MXL -20 dBFS | – |
| JITTER BUFFER | delay | one frame plus 40 ms; cut back when 100 ms over; silence after an underrun until full again | – |
| CLOCKED WRITER | processor | writes blocks of at least 5 ms on the media clock | – |
| RECEIVE FLOW | output | wbs-ndi-rxN, with the source's channels and rate | – |
| PEAK METER | meter | peak of each channel; falls by 0.9 each 20 ms without audio | – |
| AUDIO LATENCY | detector | from the sender's timestamp plus what waits in the buffer, averaged over 64 frames | – |
| TALLY SEND | control | program when the flow is routed or on air, else preview; sent back to the NDI source | – |
| VIDEO GATEWAY | processor | an outside gateway (default 127.0.0.1:8240) writes the source's video to an MXL video flow; delayed in 20 ms steps, up to 1000 ms, to match the audio | – |
