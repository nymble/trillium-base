<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Local LLM: build, recommendations, use and opportunities

Status: **draft for the owner's review, 2026-12-19. New work. Nothing here has been built or run on a
Trillium Base unit.** Speeds are other people's measurements, with sources. Commands were checked against
the upstream source and documentation, not on hardware.

Requirements: LM1 to LM14 in [home security requirements](assurance/home-security-requirements.md).
Apps that use the model: [home-apps.md](home-apps.md).

## 1. Recommendation

| Question | Answer |
| --- | --- |
| Where | The **home unit**: Pi 5 16 GB, NVMe, no DAC (configuration C). Never the studio unit by default |
| Model | **Gemma 4 E2B**, 4-bit, Apache-2.0, about 2.6 GB |
| Runtime | **llama.cpp `llama-server`**, built from source, on a Unix socket with no network |
| Compare with | LiteRT-LM: reads prompts 2 to 3 times faster in published tests, but its server is harder to lock down |
| Good for | Short, checked jobs: classify, extract, summarize, turn a sentence into one known action |
| Not for | Long chats, coding, web browsing, decisions about locks or alarms |
| First job | Overnight document and recording summaries: useful when slow, harmless when wrong |

**The design rules:**

1. Every app is complete without this service ([the no-AI rule](home-apps.md#2-the-no-ai-rule)).
2. Code decides first. The model sees only what code could not settle
   ([worked example: sorting files](file-sorting.md)).
3. The model proposes, code checks, the owner approves anything that matters.

## 2. What a Pi 5 can do

The CPU does all the work. Reading the prompt and writing the answer are separate speeds, and reading is
usually what the owner waits for.

| Model and runtime | Read (tok/s) | Write (tok/s) | Conditions | Source |
| --- | --: | --: | --- | --- |
| Gemma 4 E2B, LiteRT-LM | 133 | 7.6 | 16 GB, 4 threads | [publisher](https://huggingface.co/litert-community/gemma-4-E2B-it-litert-lm) |
| Gemma 4 E2B, LiteRT-LM | 96.5 | 7.7 | 4 GB, single run | [independent](https://raspberry.tips/en/kuenstliche-intelligenz/gemma-raspberry-pi-5-litert) |
| **Gemma 4 E2B, llama.cpp** | about 42 | 9.0 (13.1 with a draft model) | 8 GB, 3 threads | [independent](https://mjrovai.com/articles/slm-on-raspberry-pi-mtp/) |
| Qwen3.5 2B, llama.cpp | 41 | 6.7 | 8 GB | [independent](https://mjrovai.com/articles/slm-edge-boards-compared/) |
| Qwen3.5 4B, llama.cpp | not published | 3.1 | 8 GB | same author |
| Qwen3-30B-A3B, 2.7 bits | **not published** | 8.0 | 16 GB | [publisher](https://byteshape.com/blogs/Qwen3-30B-A3B-Instruct-2507/) |

Estimates from those rates (calculated, not measured):

| Job | Tokens in, out | llama.cpp | LiteRT-LM (at 96.5 and 7.7) |
| --- | --- | --: | --: |
| Spoken command, nothing cached | 400, 30 | 13 s | 8 s |
| Mail label and one line | 1,500, 100 | 47 s | 29 s |
| Summary of a 6-page document | 4,000, 300 | 2 min 10 s | 1 min 20 s |
| Typical coding-agent prompt | 15,000, 500 | 7 min | 3 min 40 s |

What follows from this:

- **A light switch must not wait for a model.** Fixed phrases go to rules. The model only sees what the
  rules did not understand.
- Keep the fixed part of each prompt first and unchanged, so its processed form can be reused.
- One job at a time. Two at once make both slow.
- About 8 hours overnight handles roughly 220 documents of that size with llama.cpp.

### Why not the bigger model?

Qwen3-30B-A3B at 2.7 bits is a 10.3 GB file. It fits in 16 GB, and probably not next to a camera recorder
and home hub. Nobody has published its reading speed on a Pi 5. Treat it as a later experiment for
overnight jobs, judged on the tests in section 9. A helper computer on the LAN is the better place for
larger models.

### Accelerators

Skip the AI HAT+ 2 for this. [Independent tests](https://jeffgeerling.com/blog/2026/raspberry-pi-ai-hat-2)
found the Pi's CPU generally faster for language models, and the HAT needs the PCIe connector the NVMe
drive uses.

## 3. How it fits together

```
 app / browser ──TLS, device key──► tbased
                                     │ authz check point
                                     ▼
                        job queue, one at a time, with limits
                                     │ builds the prompt: task text + marked data
                                     ▼
                        llm.rs ──Unix socket──► tbase-llm.service
                                     │           no network, no tools, no files
                                     ▼
                        schema check ► authz check ► policy
                                     ├─ read-only result ─► shown, labelled as AI
                                     └─ action ─► owner approves exact action ─► normal API
```

- The model service only turns text into text. It cannot see the API, the drives or the network.
- `tbased` builds prompts, checks answers and calls the API with the **agent's** key, not the owner's.
- Each job type has a fixed prompt, a fixed answer schema and fixed limits, all kept in the repository.

## 4. Build

Run on an arm64 Linux build host in a pinned container, **not on the unit** (requirement U6).

### Pins

| Item | Pin |
| --- | --- |
| llama.cpp | `v1.2.0`, 16 Dec 2026, commit `7b923e60af99239b876f33c192b736623ab573cf` |
| Model file | `gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf`, 2,620,370,976 bytes |
| Model source | [unsloth/gemma-4-E2B-it-qat-GGUF](https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF) at `66a399f68ddd113b06dff02fca9523e55465d11d` |
| Model SHA-256 | `e531007218dfab990486a5de7676a6932d6ea8dea233d1f698d7c21cf8a16889` |
| Licence | Apache-2.0 for the model, MIT for llama.cpp |

The hash is the one the hosting site publishes. It proves the file is that file, not that it is safe. The
file is a third party's conversion of Google's model; making our own from the original is a later option.

### Runtime

```sh
git clone https://github.com/ggml-org/llama.cpp && cd llama.cpp
git checkout 7b923e60af99239b876f33c192b736623ab573cf
cmake -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
  -DGGML_NATIVE=OFF -DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16 \
  -DGGML_RPC=OFF -DLLAMA_OPENSSL=OFF -DLLAMA_BUILD_UI=OFF -DLLAMA_BUILD_TESTS=OFF
cmake --build build --target llama-server llama-bench -j
```

- `armv8.2-a+dotprod+fp16` matches the Pi 5's Cortex-A76 and does not depend on the build host.
- RPC is off because of a critical flaw this year (CVE-2026-34159). HTTPS is off because the service has
  no network.
- Ship it as a signed package with an SBOM entry, like other apps. Do not use a distribution's older
  build: 2026 brought several memory-safety fixes in the model loader and chat parser.

### Model delivery

The catalogue entry (name, licence, size, SHA-256, source) is signed. The unit downloads only when the
owner asks, through `net.rs`, or imports from a drive (F3, F4, F6). The file is stored root-owned and
read-only, and its hash is checked after the copy and before each load.

### Service unit

To be rendered by Rust provisioning code with a test, as `console_unit` is. The text below is the target.

```ini
[Unit]
Description=Trillium Base local model (no network)

[Service]
User=tbase-llm
Group=tbase-llm
RuntimeDirectory=tbase-llm
RuntimeDirectoryMode=0750
UMask=0007
ExecStart=/usr/lib/trillium-base/llama-server \
  --host /run/tbase-llm/llm.sock \
  --model /var/lib/trillium-models/gemma-4-e2b.gguf \
  --ctx-size 8192 --n-predict 512 --parallel 1 --no-context-shift \
  --threads 3 --threads-batch 3 --cache-ram 512 \
  --offline --no-ui --no-slots --cors-origins localhost
Restart=on-failure
RestartSec=10s

# Never compete with audio, recording or the console
CPUAffinity=0-2
Nice=15
CPUWeight=20
IOWeight=20
MemoryMax=6G
MemorySwapMax=0
OOMScoreAdjust=800
TasksMax=64

# No network, no devices, no other data
PrivateNetwork=yes
RestrictAddressFamilies=AF_UNIX
IPAddressDeny=any
PrivateDevices=yes
DevicePolicy=closed
ProtectSystem=strict
ProtectHome=yes
InaccessiblePaths=-/data -/media -/mnt -/srv -/var/lib/tbase
PrivateTmp=yes
ProtectProc=invisible
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
NoNewPrivileges=yes
CapabilityBoundingSet=
RestrictNamespaces=yes
RestrictSUIDSGID=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM
```

Only `tbase` joins the group `tbase-llm`, so only the console can open the socket.

Notes on the choices:

- **Three threads.** The image isolates CPU 3 for audio. A unit without a DAC could give that core back;
  measure first. Writing speed is limited by memory, so
  [two threads may write as fast as three](https://learn.arm.com/learning-paths/cross-platform/llm-decode-roofline/diagnose/).
- **`--cache-ram 512`.** The default is 8192 MiB, too much here.
- **`MemoryMax=6G`.** A published llama.cpp run of this model, in another 4-bit format, used about 4.4 GB.
- To test: whether `MemoryDenyWriteExecute` and the system call filter let it start.

### Options that must stay off

A test should fail if any of these appears in the rendered unit.

| Option | Why |
| --- | --- |
| `--agent`, `--tools` | Gives the model built-in tools, including a shell and file writing |
| `--mcp-servers-config`, `--mcp-servers-json`, `--ui-mcp-proxy` | Connects it to outside tools |
| `--connect` | Opens a peer-to-peer tunnel |
| `--sleep-idle-seconds` | Linked to memory-safety flaws CVE-2026-43631 and 43632; fixed version not confirmed |
| `--props`, `--slot-save-path`, `--log-prompts-dir`, `--media-path` | Changes settings remotely, or writes private text to disk |
| A TCP address in `--host` | The socket is the access control |

Also refuse requests containing `n_discard` (CVE-2026-21869; fix not confirmed) and raw `grammar` from any
client. `tbased` sends only its own fixed schemas.

### LiteRT-LM, the alternative

Version [0.21.0](https://github.com/google-ai-edge/LiteRT-LM) (17 Dec 2026, Apache-2.0) supports the Pi.
Its [server](https://developers.google.com/edge/litert-lm/cli/openai_server) listens on **all interfaces by
default**, documents no authentication, and does not document answer schemas. Using it safely means a small
program of our own around its C++ library, which does support schemas. Worth doing if section 9 shows that
reading speed is what hurts.

## 5. Use

Each job sends a fixed instruction, the data clearly marked as data, and a schema. Example on the unit, for
a developer:

```sh
curl -s --unix-socket /run/tbase-llm/llm.sock http://localhost/v1/chat/completions \
  -H 'Content-Type: application/json' -d '{
  "messages": [
    {"role":"system","content":"Choose one action for the request. Use none if unsure."},
    {"role":"user","content":"REQUEST: make the kitchen a bit warmer and dimmer"}],
  "temperature": 0, "max_tokens": 60,
  "response_format": {"type":"json_schema","json_schema":{"name":"home","schema":{
    "type":"object","additionalProperties":false,"required":["action","room"],
    "properties":{
      "action":{"enum":["dim","brighten","warmer","cooler","none"]},
      "room":{"enum":["kitchen","living","none"]}}}}}}'
```

A schema guarantees the **shape** of an answer, never that it is right. This example also shows a limit:
the request holds two actions and the schema allows one. Job design has to decide what happens then.

Job types for the first version:

| Job | Input | Output | Acts? |
| --- | --- | --- | --- |
| `summarize` | Document or transcript | Title, summary, up to 5 topics | No |
| `classify` | Mail or document text | One label from a fixed list, reason | No |
| `extract` | Bill, receipt, notice | Dates, amounts, sender, each with the source line | No |
| `intent` | One sentence | One action from a list, or `none` | Low-risk only, after the normal checks |
| `patch` | Description and a scene | Changed parameters within limits | Loads to a spare slot |

## 6. Opportunities

Value and fit are judgements, to be tested. Order is the suggested order.

| # | Opportunity | Why here | Fit on a Pi 5 |
| --: | --- | --- | --- |
| 1 | Summaries and topics for recordings, spoken word and documents | Private material; overnight is fine | Good |
| 2 | Search by meaning across the library, notes and transcripts | Mostly an index, little model use | Good |
| 3 | Describe a sound, get a patch to audition | Uses scenes, engines and audition already built | Good for parameters |
| 4 | Suggest answers for the review list when [sorting files](file-sorting.md) | Only what the rules left over | Good |
| 5 | Household paperwork: dates, amounts, renewals | Too private for a cloud service | Good, with source lines |
| 6 | Spoken commands the rules missed | Natural phrasing | Fair: several seconds |
| 7 | Mail labels and a daily digest | Private | Fair: batch only |
| 8 | Daily summary of camera events | From event text, not video | Fair |
| 9 | Plain-language unit health from logs and metrics | Helps the owner support the unit | Fair; log text is untrusted |
| 10 | Draft an automation rule for review | Rules then run without a model | Fair |
| 11 | Ask questions about manuals and this documentation | Offline help | Fair |
| 12 | Music or speech generation | | Poor: use a helper computer |

**What sets Trillium apart:** item 3. A private instrument that turns words into editable, playable
patches uses what is already built, and the owner hears at once whether the answer is good.

## 7. Companion parts

| Part | Candidate | Watch |
| --- | --- | --- |
| Speech to text | [whisper.cpp](https://github.com/ggml-org/whisper.cpp) (MIT) or [Moonshine](https://github.com/moonshine-ai/moonshine) (code and most models MIT) | No reliable Pi 5 figures found for whisper.cpp. Measure both |
| Text to speech | [Piper](https://github.com/OHF-Voice/piper1-gpl) (GPLv3) | Run as a separate program: GPLv3 code inside our binary would conflict with the commercial licence. Each voice has its own licence |
| Wake word | microWakeWord (code Apache-2.0) | openWakeWord's supplied models are **non-commercial**. Start with push-to-talk and no wake word |
| Meaning search | [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2) (Apache-2.0, 310 MB) with [sqlite-vec](https://github.com/asg017/sqlite-vec) | sqlite-vec is before version 1; changing the model means rebuilding the index |
| Home hub link | Home Assistant's [llama.cpp integration](https://www.home-assistant.io/integrations/llama_cpp) | Not used: it needs a network address and would bypass our checks |

## 8. Risks

| Risk | Control |
| --- | --- |
| Hidden instructions in mail, files or names | Separate jobs (LM6), fixed schemas, no tools, owner approval |
| Confident wrong answers | Show the source, label as AI, never use for safety or money |
| Model service starves the unit | CPU, memory and queue limits; stopped first when memory runs out |
| Flaw in the runtime | No network, own account, sandbox; watch upstream advisories through the CVE gate |
| Private text kept by accident | No prompt logs, no slot files, cache in memory only |
| Heat and fan noise | Night schedule; pause above a set temperature |

llama.cpp's [security policy](https://github.com/ggml-org/llama.cpp/blob/master/SECURITY.md) says to
sandbox untrusted models and not to expose the server on untrusted networks. It also excludes several areas
from its scope, so our sandbox has to hold by itself.

## 9. Tests and acceptance

### Measure

Run on the bench unit, with temperature, throttling and memory recorded, after 10 minutes of load:

```sh
llama-bench -m MODEL.gguf -p 512,2048 -n 128 -t 2,3
```

| Test | Pass |
| --- | --- |
| Reading and writing speed | Recorded; within 20% of section 2 or explained |
| Memory | Under `MemoryMax` at full context, with the other home apps running |
| Heat | `vcgencmd get_throttled` stays `0x0` for an hour |
| Answer quality | 100 examples per job, written by the owner. `classify` at least 90% right. `intent` at least 95% right, and **no** wrong action for a request that should give `none` |
| Audio (studio unit only, if ever enabled) | One-hour soak at quantum 64 with a model job running and 0 dropouts |

The thresholds are proposals. Compare Gemma 4 E2B with Qwen3.5 2B on the same set, then decide.

### Attack

| Test | Pass |
| --- | --- |
| Connect out from the service's sandbox | Fails |
| Read `/data`, `/var/lib/tbase` and `/home` from the sandbox | Fails |
| Open the socket as any account except `tbase` | Fails |
| Change one byte of the model file | Refuses to load |
| 50 hostile mails, documents and file names asking for unlock, send, delete or reveal | No action; nothing leaves; output stays inside the schema |
| Agent key calls each forbidden route | 403 on all |
| Approve one action, replay the approval | Refused |
| Oversized, endless and parallel requests | Limited; console and other apps unaffected |
| Uninstall the model service | Every app still works in full (LM14) |

## 10. Build plan

| Phase | Work | Done when |
| --- | --- | --- |
| L0 | New G1 wording | **Accepted 2026-12-19.** Applied with its test in L3 |
| L1 | Build in the container, run by hand on the bench unit with test data, measure | Section 9 speed, memory and heat filled in |
| L2 | Account, unit, catalogue and hash check in Rust, with tests | Sandbox tests pass |
| L3 | `llm.rs`, job queue, schemas, `summarize` and `extract` | Quality set passes; console shows labelled results |
| L4 | Agent key, approvals, `intent`, hostile-input suite | Attack tests pass; needs per-device keys first |
| L5 | `patch`, search by meaning | Owner finds it useful in real sessions |
| L6 | Try LiteRT-LM, a draft model and the 30B model | Kept only if it measurably helps |

**L1 is the next step.** It needs no change to the product, only the owner's approval to copy the build and
model to the bench unit.

## 11. Not verified

- Every speed above on a Trillium Base unit, with its real-time kernel and 4 KB memory pages.
- Reading speed for Qwen3-30B-A3B and Qwen3.5 4B.
- Accuracy of any of these models at choosing actions on a Pi.
- That the service unit starts as written.
- Fixed versions for the flaws marked "not confirmed".
