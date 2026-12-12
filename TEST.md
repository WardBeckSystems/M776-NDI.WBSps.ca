# Test: NDI

## Automated

From the XTM ([XTM.WBSps.ca](https://github.com/WardBeckSystems/XTM.WBSps.ca)):

```sh
node tools/module-test.mjs NDI.WBSps.ca
```

It runs [test/module-test.json](test/module-test.json): `cargo test -p wbs-ndi` (the SDK's structure layouts, planar
audio read per channel, the slots, the parameters), the XTM headless on MOIP → NDI, and `GET /api/ndi` when the Tap
answers.

## By hand (needs the NDI runtime)

1. MOIP → NDI. No **NO NDI** alarm on the modules: the runtime loaded (`GET /api/ndi` → `.runtime.version`).
2. On NDI SEND 1 click INPUT and pick a tone flow: SEND lights, the lamp goes green, the bars move.
3. On NDI RECEIVE 1 click SOURCE: `<THIS MACHINE> (WBS NDI 1)` is listed. Pick it: RECEIVE lights, the lamp goes green,
   the bars follow the sender's, NDI SEND 1 reads `1 RX`.
4. ROUTING: `NDI RX 1` (wbs-ndi-rx1) is a source; patch it to a monitor and hear the tone.
5. NDI Studio Monitor or any NDI receiver on the network hears `<THIS MACHINE> (WBS NDI 1)`.
