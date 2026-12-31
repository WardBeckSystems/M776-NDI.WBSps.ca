# MIDI 2.0 profile: NDI.WBSps.ca

Draft, under the development manufacturer identifier 7D. Written by `midi2_profiles.py` of the site building tools; do not edit by hand.

## Profile messages (universal System Exclusive sub-ID 2)

| Sub-ID | Message |
|---|---|
| `20` | Profile Inquiry |
| `21` | Reply to Profile Inquiry |
| `22` | Set Profile On |
| `23` | Set Profile Off |
| `24` | Profile Enabled Report |
| `25` | Profile Disabled Report |

## ndi (bucket MOIP, 16)

Profile `7D 00 00 10 01`. Resources: ResourceList, DeviceInfo, X-State, X-ParameterList, X-Blocks, X-Blocks.

Blocks and connections: [BLOCKS.md](../BLOCKS.md).

The order is that of every control protocol of the Tap: the inputs, then the named parameters, then bare numbered controls.

### Inputs (source connected, signal state, level)

| Parameter | Kind |
|---|---|
| `inputs/ndi/ntx-N-read-N/source` | text |
| `inputs/ndi/ntx-N-read-N/state` | enum |
| `inputs/ndi/ntx-N-read-N/level_db` | number |

### Parameters

| Parameter | Kind |
|---|---|
| `ndi/rx1/enable` | bool |
| `ndi/rx1/source` | text |
| `ndi/rx2/enable` | bool |
| `ndi/rx2/source` | text |
| `ndi/rx3/enable` | bool |
| `ndi/rx3/source` | text |
| `ndi/rx4/enable` | bool |
| `ndi/rx4/source` | text |
| `ndi/tx1/enable` | bool |
| `ndi/tx1/src` | text |
| `ndi/tx2/enable` | bool |
| `ndi/tx2/src` | text |
| `ndi/tx3/enable` | bool |
| `ndi/tx3/src` | text |
| `ndi/tx4/enable` | bool |
| `ndi/tx4/src` | text |

An input reads `null` when nothing is connected, `connected` when the Tap does not measure it, `silent` or `active` when it does. A level is given only while the state is `active`.
