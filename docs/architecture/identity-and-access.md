<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Identity, access control and delegation (strawman)

Status: **strawman for review, 2026-12-14. Draft. Nothing here changes a running unit and no code
changes with this document.** It is written to be argued with. Where a decision belongs to the owner
or to another project, it is listed under [Open questions](#16-open-questions) rather than assumed.

Related: [threat model](../assurance/threat-model.md) and [requirements](../assurance/requirements.md)
(introduced by the hostile-network assurance pull request, #26), [enrollment](../enrollment.md),
[security](../security.md), [multi-unit hub](./multi-unit-hub.md), [console](../console.md).

## 0. Summary

Today one shared bearer token over plain HTTP is the whole access model: whoever holds it is
effectively root on the console, and the console is root on the unit (assurance gaps H1, H3, S1,
S7). The target is a console that is one client of one API among several (browser, the iPhone and
iPad app, the command line, other units, automation and AI agents), where every request is decided
by **one check point in `tbased`**, and every client sees only what its keys have been granted.

**Recommended model, in short.**

1. **Identity is a key.** A principal is `kid = SHA-256(public key)`. Phones, browsers, units and
   agents each hold their own key; there are no accounts and no passwords on the unit.
2. **The owner is the trust anchor, not a role.** A unit is *claimed* once, in person, by an owner
   key (or a set of owner device keys). Everything else is a signed statement that reduces to that
   anchor.
3. **Roles and groups are signed assertions.** An owner-signed attestation says "this key has
   `console-role = operator`" or "may perform `read-logs`"; a group is a KSA community (a key whose
   members enroll and accept). A role is a convenience bundle of actions; the action is what is checked.
4. **Authority to grant is a scoped, expiring, attenuating delegation** (a KSA `trust` with
   `may-delegate`). A delegate can only narrow what it holds; a widening path fails as a whole. An AI
   agent key is never a root and never receives `may-delegate`.
5. **Short leases beat revocation.** Grants expire in hours or days (agent 2 h, guest 8 h, operator and
   hub 7 d) and a session lasts 15 minutes; explicit revocation exists but is a backstop, because the
   reference engine does not yet enforce revocation on delegation paths.
6. **The decision is local and offline.** The unit holds its anchor, definitions and the statements a
   client presents, and evaluates them itself. No cloud, no CA, no directory server.
7. **Views are derived, not stored.** The server tells the client the evaluated set of actions (with
   expiry and reasons); the browser and the app both draw their navigation from that set, and the
   server still enforces every call.
8. **Name it honestly:** holder-of-key authorization certificates in the SPKI/SDSI lineage, evaluated
   ABAC-style over verified signed attributes, with a small RBAC table on top. It is not a bearer
   token system and not an object-capability system.

**Is this ABAC?** Partly: the decision is a function of attributes plus time. Section 3 explains why
that is not the whole answer and compares the alternatives.

**Hard dependency.** There is no Rust verifier for the KSA statement format yet (only the Python
prototype in the KSA project); see [Dependencies](#15-dependencies-and-phasing). The phasing below
therefore delivers the single check point, per-device keys and roles first, and plugs the KSA
evaluator in behind the same interface.

### Provenance of the inputs, and what is firm

This strawman starts from KSA (Key-centric Semantic Assertions), the key-centric protocol work in
the m-of-n organisation (specifications read at mofn main `2756ca8`; the SPEC documents are drafts), the Weft messaging project that
implements it, and the USF 2026 provenance project (mofn is its repository). Tags used below:

| Tag | Meaning |
| --- | --- |
| **[core]** | Found in the mofn draft specifications SPEC-0002 to SPEC-0005 at `2756ca8`. **Draft, not accepted**: only ADR-0003, ADR-0004 and ADR-0005 are accepted decisions; SPEC-0001 to SPEC-0005 carry status draft and byte-affecting changes are still allowed in 0.x. ADR-0002 is reopened, so ARCH-0002 P2, P3 and P6 are drafts too; cite them as current drafts. A [core] tag means "specified in the drafts", never "settled". |
| **[proposed]** | A new design in this document or from KSA, not accepted anywhere, no codes assigned. |
| **[shipped]** | Running in Weft 0.3.x on TestFlight. |
| **[spec'd]** | Outlined in Weft SPEC-0020 and UC-0001 only, never exercised. |
| **[opinion]** | A view offered by one project; undecided. |
| **[TB]** | Something Trillium Base needs that the KSA specifications do not provide. |

**The inputs point the same way, but nothing here is agreed.** KSA, Weft and USF Provenance each supplied
readings that are consistent with this strawman; none has signed off on the combined design, and the
owner has not decided. Where a claim comes from one project it is tagged; the open questions are
written for each to answer.

## 1. Scope, goals and non-goals

Goals:

- One authorization model for every client, enforced at one place in `tbased`.
- Different people and devices get different **capabilities, views and access**: owner and admin,
  operator or performer, listener or guest, maintenance, a remote unit or hub, and automation and AI
  agents.
- **Secure delegation**: a holder can hand on part of what it holds, for a limited time, and no more.
- Holds on a hostile LAN or Wi-Fi (configurations C1 to C3 in the requirements; C4 later): passive and
  active attackers on the segment, spoofed mDNS and NTP, malicious web pages, and stolen phones.
- Works with **no internet**; nothing in the decision path calls out (requirement F1, G1).
- The native **iPhone and iPad app is a first-class client**, not a wrapper around the browser page.

Non-goals (for this document): the audio-file trust question and C2PA (a separate thread that will
consult this one); encryption of the audio streams; user directories, passwords and single sign-on;
a global identity or a public key infrastructure. Per the KSA limitations, a key proves *which key
spoke and that it had standing*; it never proves that a human is who they say. The unit therefore
never claims to know a person, only a key the owner chose to trust.

Constraint from the owner: every platform, audio and service adjustment is a **repeatable Rust
routine in the codebase**, not a shell script or manual tweak; and levels and speaker volumes are
human-interface controls that software never changes except for startup defaults. Both apply to
everything below (see [implementation](#15-dependencies-and-phasing)).

## 2. Where we are today

| Fact | Where | Gap |
| --- | --- | --- |
| One 192-bit token, constant-time compare, file mode 0600 | `tbased/src/api.rs` (`gate`), [enrollment](../enrollment.md) | S7: shared by every device, not revocable per device |
| Token accepted as `Authorization: Bearer`, as a `tbase_token` cookie, and as `?token=` on the WebSocket | `gate` | N2: token in a URL and in logs |
| Public routes: `/info`, `/endpoints`, `/pair/redeem`, static files, `/recovery` | `public_path` | Intentional; stays a closed, listed set |
| Plain HTTP on :8410, Host and Origin guard | `security.rs` | S1 / H1: token and pairing code sniffable |
| Pairing: one-time 8-symbol code, 5 minutes, per-address lockout, redeemed for the token | `enroll.rs` | Redeem returns the shared token |
| Authorization is "token or not"; every authenticated route is equal | `fabric.rs` and the other route modules are merged under one `auth` layer | No notion of who, nor of what they may do |
| Console runs with effective root through the unit user's passwordless sudo and unsandboxed daemon | image config | H3: a console compromise is a root compromise |

The existing `.route_layer(auth)` over the merged routers is already the right shape for a single
check point; the change is what it checks.

## 3. Is this ABAC? Comparing the models

| Model | What it decides on | Offline and no server | Delegation | Fits a key-centric, hostile-LAN unit? |
| --- | --- | --- | --- | --- |
| **RBAC** | User has role; role has permissions | Yes, if the table is local | Weak: roles are admin-assigned, no attenuation | Good as a **display and bundling** layer; poor as the root because it needs accounts, and an admin store to defend |
| **ABAC** | Policy over subject, resource, action and environment attributes | Yes, if attributes are local | Not inherent | Right *shape of decision*; but attributes need an authenticated source. If attributes are self-asserted or fetched from a directory, it is only as strong as that source |
| **ReBAC** (Zanzibar-style relation tuples) | Graph reachability over relation tuples | Poor: needs a consistent tuple store; central by nature | Via relations | Good for sharing in large cloud products; wrong for a Pi that must decide alone |
| **Bearer capabilities** (macaroons) | Holder of the token, plus caveats | Yes, but the verifier holds the root key | Attenuation by appending caveats | A single verifier (one unit) could verify its own; hub and audit cases cannot, and a stolen token is usable by anyone |
| **Public-key tokens** (Biscuit, UCAN, ZCAP) | Signed block chain or proof chain; Datalog or command paths | Yes | Attenuation is first class | Good fit for delegation; but principals are keys with no local names, thresholds or typed vocabularies; some drafts lack revocation |
| **SPKI/SDSI-style certificates** (and KSA) | Chain of signed authorization from an anchor to the requester's key, tags intersected, validity intersected; local names; k-of-n subjects | Yes | Depth and scope bound; never widens | Best fit for *identity is a key* with offline evaluation |

Honest answer: **it is a hybrid, and the root is not ABAC.** What the unit evaluates is ABAC-shaped:
a verifier asks "does this key, at this time, have attribute *console-action = X*?", and the answer is
computed from verified attributes. Three things differ from classical ABAC:

- **Attributes are signed claims valued only through a trust path** from the unit's anchor; there is no
  directory and no self-asserted attribute that counts.
- **There are no deny rules and no resource attributes** in the native model. Denial is absence of a
  path, expiry, or a local deny-list of keys (local state, not a statement).
- **Delegation is the primitive.** Authority to grant is itself a signed, scoped, expiring statement and
  can only narrow.

The KSA reading, which this strawman adopts, is: **holder-of-key authorization certificates in the
SPKI/SDSI lineage; ABAC-shaped evaluation; an RBAC table on top for convenience and for the console's
vocabulary.** Not object capabilities: there is no unforgeable reference, and a holder cannot add
caveats offline; narrowing needs a newly signed statement. Biscuit-style offline attenuation is
attractive for agents but is not available without a trusted extension (see open questions).

## 4. Principals and keys

A principal is a key. The unit keeps ARCH-0003's distinction between an **identity key** and the
**operational keys** delegated from it, but v1 does not require owners to have a separate offline
identity key: each owner device key can be an anchor (section 7.2).

| Principal | Key and where it lives | Notes |
| --- | --- | --- |
| **Unit** | Unit identity key generated on first boot; kid shown in the claim QR and used to pin TLS. Software, mode 0600 today; sealed to the device at C4 (requirement T3) | The unit signs its audit log and its login challenge answers |
| **Owner** (and admin) device | **iPhone or iPad: Secure Enclave P-256 key, non-exportable**. Mac: Secure Enclave key too, or a software key in the Keychain. Command line: software key, encrypted at rest | One key per device; Secure Enclave keys cannot be copied, so each of an owner's devices enrolls separately. A lost phone is one revocation |
| **Operator, guest, maintenance** | App as above, or a browser key (below) | |
| **Browser** | A non-exportable WebCrypto key in IndexedDB (no browser client or browser key exists
in Weft to reuse). **[core]** suite 1 (Ed25519) is software only; **[proposed]** passkey (WebAuthn, P-256) needs a new suite | Script running in the page can still *use* the key, so the console's Content-Security-Policy (A8, gap S6) is a hard prerequisite |
| **Hub or remote unit** | Its own unit identity key | Enrolled as a peer: the owner key delegates a scoped, short-lived role to it, with no `may-delegate` (section 7.5); never by mDNS name |
| **Automation and AI agent** | Its own key, `controller` self-claim "AI agent" (only a claim) | Authority comes only from owner attestations; see section 10 |

**Separate keys per role.** A key that is online and can sign grants is a high-value target, so
each function uses its own key with a short lease: the owner device keys, the **onboarding service
key** (guests only), the **unit audit key** (signs log heads), the **time-signing** role of the owner
device, and each agent. No key is reused across protocols or roles (SPEC-0002 §13.2 discourages
cross-protocol key reuse).

**Suites.** **[shipped]** Weft signs with Ed25519 (KSA suite 1). The KSA interop vectors it passes
(44 positive and 13 negative) are **Ed25519** vectors. The app's Secure Enclave keys are P-256 and
verify only Weft-to-Weft. The Secure Enclave only produces P-256 ECDSA, so hardware-bound device
identity needs KSA suite 2 (`p256-cbor-sha256`). **[core]** mofn reserves code 2 but has not
specified it.

| Suite | Code | State |
| --- | --- | --- |
| Ed25519 | 1 | Specified (draft), vectors pass |
| ECDSA P-256 | 2 | Reserved, **not yet specified** (Secure Enclave) |
| Codes 3 to 7 | | Reserved, unassigned |
| RSA | none | No RSA suite exists, and none is proposed |
| ML-DSA-65 | 8 | Provisional, no vectors yet; only ML-DSA-65 is covered |

**No code is assigned without the owner's sign-off, and "provisional" is not approval.** An
unknown suite is a deny, never an allow. Until suite 2 exists, a P-256 key cannot get a KSA
kid; the interim identifier for a Secure Enclave or passkey public key is the **SHA-256 of its
SubjectPublicKeyInfo (SPKI), carried as a digest value**, which is not a kid. Weft's draft: raw 64-byte r‖s signatures, SEC1 compressed 33-byte public keys,
`kid = SHA-256(point)`; whether low-S is required or normalised is an open mofn question
(section 16), and low-S handling is not verified in Weft's code (its suite 2 support sits behind an
`allowP256` switch); until suite 2 vectors exist Weft treats suite-2
statements as "verify-pending", never as allow. Trillium Base does the same: **an unverifiable
statement is never an allow.**

**Key creation rules (iOS), from Weft's experience [shipped].**

- Use **one `LAContext` per operation**; re-using one broke every signature with CryptoTokenKit error
  -5. Surface authentication failures to the user; never retry silently.
- Keychain error -34018 means a missing entitlement from bad signing; the app has a **Keychain health
  probe** in its diagnostics screen.
- Never assume signatures are reproducible (CryptoKit's Ed25519 is randomized): do not use a signature
  as an identifier. Refer to a statement by its **statement digest: SHA-256 of its signed TBS
  bytes**.
- Put **expiry and scope inside the signed statement**, not in server rules. In the draft specs,
  statements are closed maps with **no audience field** (SPEC-0002 §7.1). Expiry is
  `valid.not-on-or-after`; scope is an attribute range in a `trust` statement; **audience belongs
  to the presentation** (SPEC-0001 §8.1). A per-statement audience would be a new attribute, so it
  is [proposed]. (Weft's lesson said "audience inside the signed statement"; this is the corrected
  reading from KSA.)

**Synced passkeys are not device keys.** Platform passkeys on Apple devices sync through iCloud
Keychain, so a passkey is not bound to one device and cannot serve as the hardware-bound identity.
The app therefore generates its own Secure Enclave key; passkeys are for browsers, and only after the
WebAuthn suite below. **[opinion, Weft]**: map a passkey to the KSA identity with an `attestation` signed by an
already-trusted key (for example the owner's device key) about the passkey's public key, as a
credential of that device. The passkey is then a foreign identity claim, not a principal, and it
cannot `key-publish` itself. Nobody may publish another party's key: under the mofn validation rule
V8, `key-publish` and `self` must name the speaker's own key.

## 5. Vocabulary: roles, actions, views

### 5.1 Actions are what is checked

**[proposed]** KSA's `console` vocabulary has two definitions, published with `define`: `console-role`
(enum: operator, guest, maintenance, hub-unit) and `console-action` (enum: read-status, play, routing,
settings-write, read-logs, service-switch, pair-device). The owner is not a role: the owner is the
anchor. The role-to-action expansion is a **local table on the unit**, because KSA definitions carry
no code. This strawman extends the action list for what the console actually does **[TB]**:

| Action | Covers (route families in `api.rs`) | Step-up |
| --- | --- | --- |
| `read-status` | status, info, graph, meters, scenes list, library lists, WebSocket status and meters frames | |
| `silence` | `/panic` and stop-all. Granted to every role, including guests, as a safety control | |
| `play` | engines start and stop, sound and program, MIDI input, audition, queue and transport | |
| `level` | master and mixer level controls (human-interface controls; granted explicitly, never implied by `play`) | |
| `routing` | graph connect and disconnect, MIDI router, AES67 and audio-over-IP, AirPlay sender choice | |
| `scene-write` | scene save, load, delete | |
| `record` and `read-recordings` | recording control; downloading recordings | |
| `library-write` | library and sample management | |
| `settings-write` | settings, setup, EQ and calibration, per-device settings | |
| `read-logs` | logs, audit export, diagnostics | |
| `service-switch` | start and stop services, SSH switch, Bluetooth pairing window | yes |
| `pair-device` | issue pairing codes, guest offers; list and revoke devices | yes |
| `storage-admin` | attach, eject, format, and drive tests | yes |
| `update-apply` | apply or roll back an update; firmware flash | yes (typed confirmation as today) |
| `recovery` | recovery page actions | local only |

"Step-up" means the request must carry a **fresh user-presence signature** (Face ID or Touch ID on
the Secure Enclave key, or a second owner device) in addition to the session. This matches the
existing rule that firmware writes need a typed confirmation, and requirement G6.

Use **scalar attributes** (enum or integer values) for console-role and console-action, not
record types: a record type (SPEC-0003 §6, kind 9) cannot be range-scoped, and cannot be
delegated (SPEC-0003 §5.4, SPEC-0004 §6.3 item 4).

### 5.2 Roles are bundles

A role is only a name for a set of actions, held in a table on the unit (and shipped in the image so
it is reproducible). The owner can also attest individual actions, as in the agent example below.

| Role | Intended holder | Actions |
| --- | --- | --- |
| **owner** | The anchor: owner device keys | All, including `pair-device` and `recovery`. Not a statement |
| **admin** | A key the owner has delegated *grant authority* to (a `trust` with `may-delegate`), not a role value | All except ownership transfer and anchor changes; may grant any role below, depth bounded |
| **operator** (performer) | A performer or house operator | read-status, silence, play, level, routing, scene-write, record, library-write |
| **listener** (guest) | A visitor | read-status, silence, play; `level` only if granted |
| **maintenance** | A technician, short lease | read-status, read-logs, settings-write; no `play`, no recording access, no `service-switch` |
| **hub-unit** | A remote unit or hub | read-status, routing (own streams only), and the peer API; nothing user-facing |
| **agent** | Automation or an AI agent | Never a bundle; individual action grants with a lease (section 9) |

### 5.3 Views are derived from granted capabilities

The server exposes **`GET /api/v1/session/capabilities`**: the evaluated set of actions for the
current session, the earliest expiry among the supporting statements, and, for each denied action
asked about, the reason (for example `no-path`, `not-valid-at-time`, `widening`). The browser console
and the native app render **the same view manifest** from it: each view lists the actions it needs,
and the client shows the view, shows it read-only, or hides it. The manifest lives in the codebase
(a typed Rust table, served to clients), so the two clients cannot drift.

| View | Needs | If missing |
| --- | --- | --- |
| Overview, meters | read-status | Not shown |
| Sounds, keyboard, engines | play | Read-only |
| Signals (patch panel, mixer) | routing, level | Read-only |
| Scenes | scene-write | Load only if `play` |
| Recording | record, read-recordings | Hidden |
| Library | library-write | Browse only |
| Settings, EQ | settings-write | Read-only |
| Services | service-switch | Hidden |
| Updates, firmware | update-apply | Status only |
| Storage | storage-admin | Hidden |
| Devices and access (pairing, who has access) | pair-device | Hidden |
| Logs and audit | read-logs | Hidden |

Hiding is courtesy. **The server enforces every call**, and a client that shows a view it was not
granted gets 403 from the same check point.

**Showing status.** A status or trust badge in the console ("guest", "granted by the owner",
"created on this unit") is drawn from an evaluation against the unit's anchors and shows **who
said it, not that it is true** (SPEC-0004 §10.4). Badges never claim more than the verdict.

## 6. The check point

**One function decides every request.** In `tbased` it replaces the `auth` layer in `api.rs` and
nothing else may authorize:

```text
request ──▶ TLS (pinned) ──▶ Host/Origin guard ──▶ authn: session ──▶ authz::decide(principal, action, ctx) ──▶ handler
                                                                           │
                                       local state: anchors, definitions, held statements, deny-kids,
                                                    time floor, route table  ──▶ Decision + reasons ──▶ audit
```

- **Route table.** Every route is registered through a typed constructor that takes its `Action` (or the
  explicit marker `Public`), for example `guarded(path, Action::Routing, handler)`. A route cannot be
  added without one. A unit test enumerates the finished router and **fails the build if any route is
  unclassified or if the public set changes without an update to a reviewed list** (today:
  `/info`, `/endpoints`, the pairing and login endpoints, static files). The same table produces the view
  manifest and the documentation of the API.
- **Decision type.** `Allow` or `Deny`, with reasons from the **closed reason-code registry**
  (SPEC-0004 §14.2: `revoked`, `no-path`, `widening`, `depth`, `threshold-not-met`, `work-bound` and the
  rest), plus the earliest expiry. Where the evaluator could not evaluate a statement (for
  example a suite-2 statement the build cannot yet verify, or a missing definition) the draft
  specs give the neutral unknown **"not evaluated"** (SPEC-0004 §10.4). The unit treats
  not-evaluated as a deny for access and records it with that wording. Fail closed. No new reason
  code is introduced; adding one would need a specification change.
- **Evaluator behind a trait.** The decision calls an `Evaluator`. Phase 0 is a local per-device table;
  Phase 2 is the KSA evaluator. Handlers and clients do not change between them.
- **Evaluator output.** Weft's `weft-eval` returns per-check reasons plus a `decision_digest`.
  Weft's ADR-0012 specifies admit, deny or indeterminate, but the shape of the current result is
  unverified. The console's capability manifest (section 5.3) should carry the **verdict, the
  reasons and the decision digest**, and anything from `weft-eval` is treated as the old byte
  profile until the port.
- **WebSocket.** Authorized at upgrade (no token in the URL; the first frame authenticates), then
  each inbound message class is classified (a `midi` frame needs `play`; a meters subscription needs
  `read-status`). The connection is closed when the supporting lease expires.
- **Decisions are cached** per session until the earliest expiry of the statements in the path and are
  recomputed on any change to anchors, revocations, local deny-list, or the time floor.
- **Cost bounds.** Cheap checks first (size limits, known kid, per-source lockout reusing the enrollment
  limiter), expensive signature work only afterwards; the KSA work bound (at most 256 derived
  community members, `work-bound` means no) applies. A request that exceeds a bound is denied.
- **Callers.** The browser, the app, `tbasectl`, other units and agents all use the same HTTP API and
  the same check point. The command line on the unit itself uses a loopback or Unix-socket path with
  the unit-local owner credential (the break-glass in section 7.6), still through `decide`.

## 7. Enrollment and pairing ceremonies

Every ceremony ends in signed statements held by the parties; none ends in a shared secret.

Weft's current key card is a Weft-specific `weft://` URL read with the platform's barcode scanner,
not yet a KSA `self` statement. Once it is one, one ceremony can serve both apps. Weft's
fingerprint compare is not verified, so this document does not cite it as shipped.

The existing one-time pairing code and its state machine (`enroll.rs`: 5 minute expiry, single use,
per-address lockout, at least 40 bits of entropy) are **kept as the out-of-band proof of presence**
and no longer redeem a token.

Two rules from the KSA specifications shape every ceremony below.

- **A key speaks only for itself.** `key-publish` and `self` name the speaker's own key (mofn
  validation rule V8). A unit cannot publish a phone's key, and nobody can publish a passkey's or an
  X.509 certificate's key. A foreign credential (an X.509 certificate, a passkey, an app-attest
  object) is a **foreign identity claim** (ARCH-0001 R-I-05) that is imported out of band into the
  key store (SPEC-0002 §10 item 2). **It is not a principal.** A key we already trust may sign an
  `attestation` about it, targeting a description or a digest value (the SHA-256 of the SPKI for a
  P-256 or X.509 key), and that statement is evidence, never a new identity. Acceptance of such a
  mapping, like acceptance of an anchor, needs a person or organisation, or a recorded policy
  (SPEC-0004 §4.4). A device or agent persona cannot accept anchors by default (W-15).
- **Delegate a scoped, short-lived role; do not hand over the key.** The owner key gives a unit or
  device key a role (or an action set) with a validity window and **no `may-delegate`**. A stolen key's
  damage is then bounded by the delegation's remaining validity. **[opinion, Weft]** (Weft has shipped
  no delegation; its trust statements are still test data.)

### 7.1 Claiming a unit (first ownership)

A fresh unit is **unclaimed**. This is the dangerous moment on a hostile network (trust on first
use), so it is made physical:

1. On first boot the unit generates its identity key and shows, **on the HDMI console and the local
   screen only**, a claim QR: the unit kid, the TLS certificate hash, a one-time claim code (the
   existing generator) and an offer id. The claim endpoint answers only while a claim window is open
   (5 minutes, opened by physical presence or a local command) and only over the pinned TLS channel.
2. The owner's app scans the QR, connects with TLS pinned to the QR's hash, and checks that the server
   proves possession of the unit key over a fresh nonce (so a different device on the LAN cannot
   answer for the unit even if it learned the code).
3. The app creates a Secure Enclave key (section 9), signs its own `key-publish` and `self`, and signs
   the claim: its kid, the unit kid, the nonce and the code, under a domain-separated label.
4. The unit shows the **owner kid fingerprint** on the HDMI display for a visual compare (or a short
   authentication string shown on both). The owner confirms physically (a key press or the local
   command).
5. The unit writes the owner kid as its **anchor**: a local, unsigned act of acceptance by a
   human-controlled persona (KSA: anchors are local decisions; a signed trust becomes an anchor only
   by a local act, ADR-0003 D3; acceptance needs a person or organisation, or a recorded policy,
   SPEC-0004 §4.4; a device or agent persona cannot accept by default, W-15). The physical
   confirmation is that human act. The claim endpoint closes permanently. The shared token is retired
   (section 7.6).

The unit's anchor list is its *context* in KSA terms. It is small, human-reviewable and shown in the
console under Devices and access.

### 7.2 Anchor shape: one key, a set, or a community

Options for who the anchor is. **[proposed]**; recommendation first.

| Option | How | Trade-off |
| --- | --- | --- |
| **A. Each owner device key is an anchor** (recommended for v1) | The claim adds the first device; the owner's other devices are added by an existing owner device (7.3), written into the anchor list on the unit after a step-up | Simple, offline, no extra key to protect. Losing a phone means removing one anchor entry; local state |
| B. Owner community as the anchor | The anchor is a KSA community key; devices enroll and accept (ADR-0009, default membership 30 days); anchor is "1 of the community" | Fits the model and gives threshold options (for example 2 of n for step-up). The community key needs a custodian; more moving parts |
| C. Offline owner identity key delegating to device keys | ARCH-0003 identity and operational keys | Strongest recovery story; needs an offline key ceremony most owners will not run |

Option A can be upgraded to B without changing handlers, because the anchor list sits behind the
evaluator trait.

### 7.3 Adding another owner device (phone, tablet, Mac)

An existing owner device displays an add-device QR (kid of the unit, a fresh one-time code, a
nonce). The new device signs its own `key-publish` and acceptance with the code as proof of
presence; the existing device approves with Face ID (step-up) and signs the unit-local anchor
addition **or**, for a non-owner device, a role attestation. Everything travels over the pinned
channel to the unit, never through a server.

### 7.4 Guests, operators, maintenance

1. The owner (or an admin) opens **Invite** in the app or console: chooses role or actions, lease,
   and optionally a unit scope.
2. The unit mints an **offer**: a QR carrying the unit kid, certificate hash, an offer id and a
   one-time code, **valid 5 minutes**; the owner approves it before it is used.
3. The guest's browser or app generates a key, signs its own `key-publish` and a membership
   acceptance, and proves possession of the code. A browser guest is on the weaker browser profile
   (section 8.4).
4. The unit's **onboarding service key**, which the owner trusts only about `console-role ∈ {guest}`,
   one hop, no onward delegation **[proposed]**, signs the guest role with an 8 hour lease. It cannot
   mint an operator or an administrator, so compromising the onboarding key yields at most guests.
5. Operators and maintenance are granted by the owner or an admin (their device signs; step-up),
   never by the onboarding key.

### 7.5 Another unit, a hub, a remote unit

Peers are enrolled by the owner exactly like a device: both units show their kid; the owner's device
scans both, and signs **a role for the remote unit's key** (`hub-unit`, scoped to the actions the peer
API needs, **7 day lease, no `may-delegate`**), plus the reverse. Peer connections use mutual TLS
pinned to the kid, never the mDNS name (requirement N5; N8). A hub acts only with its own role; it
can never act as a user. Where a hub forwards a user's request, the user's own statements and
signature travel with it (so the hub is not a confused deputy). Relay-node enrollment, where a Pi
or a Mac mini joins as a relay, is an existing KSA use case flow **[spec'd, Weft UC-0001]**, but
Weft has no worked flow (one outline row, F-OPS-01). This section would be the first worked
version, which Weft could then adopt.

### 7.6 Break-glass and recovery

- The shared token is **retired at claim**. On a unit that was paired before the upgrade, the token
  keeps working until the owner claims it from the app, then it is deleted (a repeatable
  `trillium-base claim` routine; the old token cannot be re-enabled remotely).
- **Local recovery**: a person with physical access (HDMI plus keyboard, or the SSH key where SSH is
  enabled) can run `trillium-base recover` to open a new claim window, add or remove an anchor, or reset
  the unit. Physical access is outside what this model defends before C4; the action is logged and
  shown on the HDMI display.
- In C0 (lab) the token may stay as a documented development convenience, as the requirements allow.
- The recovery page remains local only (loopback) for state-changing actions.

## 8. Login, sessions and the channel

### 8.1 Login (mutual proof, no shared secret)

**[proposed]** KSA's presentation protocol, using the proof-of-possession label `KSA-POP-SIG-v1`:

1. Client asks the unit for a challenge. The unit returns its kid, a nonce, and its current time
   record (section 11.3).
2. The client sends a **presentation**: the statements that support its claim (its role or action
   attestations and any delegation chain), an `audience` equal to the unit kid (audience is a
   presentation field, SPEC-0001 §8.1; statements have none), the unit's nonce, its
   own nonce, and the public key of a **session key**, all signed by the client's device key.
3. The unit evaluates **locally**: `{context: console, subject: [1, kid], has: [console-action=…], at: now}`
   and gets yes or no with the path and verdict lines. It also signs the client's nonce so the client
   knows it is talking to the unit it paired with (not an mDNS impostor).
4. On success the unit returns a **15 minute session bound to the client kid and session key**, and
   the evaluated capability set (section 5.3).

### 8.2 Requests

- Every state-changing request and every WebSocket frame that changes state carries a signature from
  the **session key** over the method, path, body hash and a counter (the same idea as DPoP, RFC
  9449, but over our keys). A stolen session id is not enough.
- Read-only asset fetches that a page cannot sign (cover art in an `img` tag) use a short-lived,
  **HttpOnly, Secure, SameSite=Strict** cookie bound to the session. Whether this exception is
  acceptable is an open question.
- No secret appears in a URL; the WebSocket authenticates with its first frame (requirement N2).
- Sessions are 15 minutes and are renewed by presenting again; the device key is touched (and so Face
  ID may be asked) only when a lease or step-up requires it, not on every request.

### 8.3 Transport

TLS is mandatory off loopback in C1 and above (N1, N3). The unit's TLS key is its identity key (or
is certified by it), so **pinning the certificate hash is pinning the kid**; the QR carries both.

- **Native app and command line: pin.** The app compares the presented key with the one from the
  claim QR on every connection. A network attacker who cannot present that key sees only TLS errors.
- **Browsers cannot pin a self-signed key.** A browser needs a certificate it already trusts. Options,
  all with costs: (a) a private CA profile installed on each browser device by the owner; (b) a
  public name with a publicly trusted certificate, which needs the internet and is unavailable in C3;
  (c) the browser is limited to a reduced profile (read-status, silence, play) when no trusted
  certificate exists, and full capability goes through the app. The app-layer mutual proof in 8.1 still
  runs inside TLS, so a certificate warning is never the only defence. **This is an owner decision.**

### 8.4 Browser profile

Software Ed25519 key, WebCrypto non-extractable, kept in IndexedDB (browser support to be verified in
the Safari and Chrome versions that matter). It is only as safe as the page: a Content-Security-Policy
with no inline script and reviewed output escaping (A8, gap S6) is a **precondition** for any browser
role above guest. Browser sessions are capped below the app's (shorter leases, no step-up actions, no
pairing authority). A passkey path is deferred to the WebAuthn suite (open question to KSA and an
owner sign-off).

### 8.5 Command line

`tbasectl` uses a software key encrypted at rest (suite 1), enrolled like any other device, over the
pinned channel. On the unit itself it can use a Unix socket and the unit-local credential, still
through `decide`.

## 9. The iPhone and iPad app as a first-class client

The app is not a view of the web page. It is a client of the same API with a Secure Enclave device
key; the browser is the secondary client. The model is client-agnostic: **one API, one check point.**

| Concern | Design |
| --- | --- |
| Device key | P-256 in the Secure Enclave, non-exportable; access control requires the device to be unlocked and user presence for step-up. Each device has its own key (the Secure Enclave cannot be synced); each enrolls separately. Needs KSA suite 2 **[proposed]**; interim Ed25519 in a software-wrapped Keychain item is a fallback the owner must approve |
| Pairing from the phone | The claim and add-device ceremonies of section 7 are native: scan the QR on the unit's HDMI or another owner device. The app also shows who has access and can revoke |
| Pinning | The app pins the unit's key from the QR; no certificate authority involved |
| Views | The app renders the same view manifest as the browser (section 5.3). New views are added by data and by the app's release, never by guessing from the role name |
| Offline and remote | The app keeps its statements and the unit's anchor evidence; it can connect to a unit on any link with no internet (section 12). When the owner's device is not reachable, leases already held keep working until they expire |
| Background | No capability is exercised in the background except explicitly granted automation; background refresh of statements is allowed, signing is not (no key use without a foreground user gesture, except the already-open session key) |
| Diagnostics | A **Keychain health probe** and a visible, non-silent display of authentication failures **[shipped lessons, Weft]**. One `LAContext` per operation. The probe lives in Weft's `WeftCrypto` Swift library; it is not packaged separately today, and splitting it out is an owner decision |
| Shared key with other apps | Secure Enclave keys never leave the device, and a Keychain access group shares references only between apps from the same developer team. Weft's advice is not to embed its whole WeftKit framework; the reusable pieces are its `WeftKSA`, `WeftCBOR` and `WeftCrypto` Swift packages, which are self-contained. **[opinion, Weft]** each app gets its own Secure Enclave device key, which the owner attests as a device of the owner's key. A shared wallet is the owner's choice, not a default |
| App integrity | Optional Apple App Attest as *evidence* (an attestation by the unit's anchor about the key: "genuine app instance"), never as authority |
| Lost or stolen phone | The owner revokes that device's statements from another device and the unit adds a local deny-kid at once; the remaining lease is the worst case. Secure Enclave non-exportability means the key cannot be moved to another device |

## 10. AI agents and automation

**An agent key is a principal like any other, with the narrowest possible, shortest-lived
grants.**

- **Authority comes only from the owner.** The owner (or an admin) signs an attestation about the
  agent's key: individual `console-action` values (for example `read-logs`) with a validity window
  (`valid.not-on-or-after`). Statements carry no audience, so the unit binding is the unit's own
  anchor and local policy, and the presentation names the unit as audience (section 8.1).
- **An agent is never a root and never holds `may-delegate`** (ARCH-0003 W-15; SPEC-0004 §9). Even
  if its self-claim says "person", the unit does not rely on a controller self-claim (SPEC-0004
  §4.5); the owner simply never issues delegation to an agent key, and a widening path would fail anyway.
- **Own key per agent and per task.** Each agent has its own key; a key is not shared between
  agents or reused for another role.
- **Lease: 2 hours** [proposed], one task. Renewal needs the owner (or a renewer, if the owner
  delegates that, an open question).
- **Never an action in the step-up set** (service switch, pairing, storage, update, recovery). Those
  need a present human; this is the technical form of requirement G6.
- **No secrets in the agent session.** An agent holds no unit token, no SSH key and no signing key
  (G2); a session that reads untrusted text (issues, web, logs, station data) holds no write
  credential (G4). Reading logs is allowed; acting on what the logs say is a separate, human decision.
- **Audit.** Every agent action is in the signed audit log with the grant that allowed it (section 13).
- **The product itself calls no AI service** (requirement G1; a test enforces it). This section
  concerns external agents that drive the unit through its API.

### Example statements (form [core], definitions [proposed])

Neutral names; hashes, kids and signatures are placeholders.

```yaml
# The owner grants an AI agent one action for two hours (a value, not a range).
kind: attestation
suite: ksa-ed25519-sha256
says: '0x<owner-kid>'
this: {key: '0x<agent-kid>'}
valid:
  not before: "2026-12-15T01:00:00Z"
  not on or after: "2026-12-15T03:00:00Z"
  issued: "2026-12-15T01:00:00Z"
body:
  has:
    - type: {definition: '0x<console-definition-id>', label: console-action}
      value: read-logs
signed: {value: '<sig>'}
---
# The owner gives a hub unit a seven-day role. No may-delegate; the unit cannot pass it on.
kind: attestation
suite: ksa-ed25519-sha256
says: '0x<owner-kid>'
this: {key: '0x<hub-unit-kid>'}
valid:
  not before: "2026-12-15T01:00:00Z"
  not on or after: "2026-12-22T01:00:00Z"
  issued: "2026-12-15T01:00:00Z"
body:
  has:
    - type: {definition: '0x<console-definition-id>', label: console-role}
      value: hub-unit
signed: {value: '<sig>'}
---
# The owner delegates grant authority for one action to an operator, one hop (a range).
kind: trust
says: '0x<owner-kid>'
this: {key: '0x<operator-kid>'}
about: [{type: console-action, range: [read-logs]}]
may-delegate: {depth: 1, ranges: [{type: console-action, range: [read-logs]}]}
valid: {not on or after: "2027-01-14T00:00:00Z"}
```

## 11. Expiry, revocation and time

### 11.1 Leases (short validity first)

| Subject | Lease | Renewed by |
| --- | --- | --- |
| Session | 15 minutes | Re-presenting statements |
| Agent | 2 hours | The owner or admin, per task |
| Guest | 8 hours | The onboarding key, after owner approval |
| Operator, maintenance | 7 days (maintenance: the visit) | Owner or admin |
| Hub or remote unit | 7 days | Owner device or a delegated renewer |
| Admin (grant authority) | 30 days | Owner |
| Owner anchors | No expiry (local entries), reviewable | Owner |
| Pairing or offer code | 5 minutes, single use | New code |

**[proposed]** values; they are the long end of what each role should hold. The owner may shorten them.

### 11.2 Revocation

- **[core, specified]** `revoke` by the speaker names the digest of one of its own statements and
  takes effect at its `not-before`; it needs `issued`. Rotation is succession. A compromised key
  cannot rotate.
- **No supersede for attestations.** The draft specs have no way to replace an attestation in
  place. A corrected or changed grant is **the speaker's `revoke` of its own statement plus a new
  attestation**, or simply a short `valid` window. This shapes the renewal question in section 16.
- **[core, gap]** The reference engine currently applies revocation only to name bindings. For
  delegation paths and attestations it considers none and reports "0 revocations considered", so
  **short validity is the only enforced control** (mofn PLAN-0002 §4.1.2, LIMITATIONS). The model
  above therefore relies on leases and the local deny list. Trillium Base needs delegation revocation
  enforced **[TB]** and states that dependency.
- **Local deny list** (local state, not a statement): the owner or admin can deny a kid at once from
  any enrolled device; entries are signed by the owner device for audit and expire only when removed.
  This is the fast path for a lost phone.
- **Revocation delivery** to a unit that was offline or partitioned: the next presentation or
  owner contact carries current revocations; every verdict reports how many revocations the unit
  held; a unit that has not seen owner contact for longer than the longest lease **fails closed for
  step-up actions** and shows the age of its revocation view.

### 11.3 Time

Validity needs a trustworthy clock, and a hostile LAN can spoof NTP (gap H5, requirement N13).

- **Monotonic first.** Lease and session expiries are enforced against the monotonic clock from the
  moment a statement was accepted; wall-clock time only decides *which statements are valid when they
  arrive*.
- **Time floor.** The unit never evaluates at a time earlier than its time floor, and it ratchets
  that floor **only on its own audit log, or on authenticated time** (NTS, or an owner-signed time
  record) **[proposed]**. It **never** ratchets on a statement's `issued`, which is the speaker's
  own claim (SPEC-0004 §7.2): one forged far-future `issued` would otherwise expire everything.
- **Time statements carry their source and uncertainty.** Each time record the unit uses or logs is
  `{t, source, uncertainty}` with `source` one of `nts` (authenticated), `ntp`, `rtc`, or `none`
  (manual or unknown). An owner device may sign a time record for a unit with no authenticated time.
  Rules: a boundary check within the uncertainty fails closed (a statement that might have expired
  is treated as expired, one that might not yet be valid as not yet valid); `ntp`, `rtc` and `none`
  cannot extend a lease, only `nts` or an owner-signed record can set the floor forward by more than
  a bounded step. **[proposed; the time-source field is not in KSA today]**
- A skewed or reset clock causes leases to look expired (a denial), not extended.

**No field results to borrow.** Weft reports that leases, clock skew, partitions, split-brain
administration and kid truncation are not handled in its shipped app; its only expiry is a
server-side time-to-live on the delivery store. Trillium Base cannot take these from experience
and must test them itself (section 15).

## 12. Offline operation and remote access

- **Offline by construction.** The unit decides from its anchors, definitions and the statements the
  client presents. No cloud service, directory, or CA sits in the decision path (C3, requirement F1).
  The app and the unit work on a bare local link.
- **Offline phone.** The app holds its device key and its statements; leases it already holds keep
  working until they expire. Renewal needs the owner or the renewer. For an event with no owner
  contact, the owner pre-issues leases up to the maximum above; this is the trade-off between
  offline convenience and exposure.
- **Remote access.** The security of the model does not depend on the transport, because identity,
  pinning and per-request signatures are application layer. That lets remote access be **opt-in and
  transport-agnostic**: over a hub relay that forwards TLS bytes it cannot read, or over a tunnel the
  owner already operates. **No inbound exposure to the internet by default** (an off-by-default
  setting, treated as C2 when on). A remote request is the same API with the same check point; there
  is no separate "remote" privilege level, only the grants the client already holds, and optionally a
  shorter lease cap for remote sessions.
- **Multi-unit.** Each unit evaluates for itself against its own anchor. An owner of several units
  attests each unit's key; a hub holds only the roles it was given, and a user's request carries the
  user's statements across the hop.

## 13. Audit log

**[TB]** KSA specifies verdicts (each answer has verdict lines and reasons and reports the evaluation
time and revocation count) but **no audit log**. Proposed:

- **What is logged:** logins and failures; every state-changing action (kid, action, route class,
  result); every Deny, and every not-evaluated case, with reasons; pairing, claim, add-device, invite; role and
  lease changes; local deny-list changes; recovery and break-glass; step-up use; time record changes.
  **Never** secrets, tokens, codes, or request bodies.
- **Format:** append-only, one record per line, each with a sequence number, monotonic and wall time
  with source and uncertainty (11.3), principal kid, action, verdict, reasons, the digests of the
  statements relied on (statement digests: SHA-256 of each signed TBS), and the number of revocations considered; each record contains the hash of
  the previous one.
- **Signed:** the unit key signs the chain head at intervals (for example every 60 seconds and at
  every step-up action), so removal or edit of records is detectable. The log may later be expressed as
  KSA attestations by the unit key about each decision, if KSA defines a type for it. Note that a
  KSA **record type** (SPEC-0003 §6, kind 9) has delegation 0, so only keys an anchor trusts
  directly can speak it, and it cannot be range-scoped. Where a trust range must scope something,
  prefer scalar attributes.
- **Bounded:** rotation keeps the last signed head as the new chain anchor; export with
  `trillium-base audit export` and check with `trillium-base audit verify`. Persistent journal storage
  already exists (requirement P5, P7).
- **Limits:** in C0 to C3 a person with root on the unit can rewrite the log; the signed head is exported
  to the owner's device so tampering shows. Sealing the key and the log is C4 (T2, T3, T6).

## 14. Hostile LAN and Wi-Fi: how the design answers

| Attacker on the segment | Today | With this design |
| --- | --- | --- |
| Sniffs HTTP, steals the token or pairing code | Works (H1) | No shared secret; TLS pinned; the code is proof of presence only and useless without the key |
| Spoofs the unit by mDNS name | Client trusts the name (H2) | Clients authenticate the unit by kid and pinned key; mDNS only finds candidates (N5, N8) |
| Replays a captured session or request | Token is replayable | Per-request signature from a session key, counter and nonce; short sessions |
| Man-in-the-middle at first pairing | Possible | Physical claim, QR carries kid and cert hash, human fingerprint compare on HDMI |
| Spoofs NTP to revive an expired lease | No leases | Monotonic expiry, time floor, source and uncertainty fail closed (H5) |
| Malicious web page in the owner's browser (CSRF, DNS rebinding) | Host and Origin guard (met) | Still in place; plus session key binding and CSP |
| Script injection in the console page | Token in cookie and page | Keys non-extractable but usable by the page, so CSP and escaping are preconditions; step-up actions unavailable to browsers |
| Steals a phone | Token on the phone | Secure Enclave key needs unlock and presence for step-up; revoke or deny-kid; remaining lease is the bound |
| Compromises a hub | Token | Hub holds only its role, no user authority, no `may-delegate` |
| Rogue or injected AI agent | Unit token | 2 hour, single-action leases; no step-up; audit |
| Floods the unit with expensive verification | | Cheap checks first, per-source lockout, bounded work (`work-bound` means no) |
| Downgrades suite or channel | | Verifiers reject unknown or unsupported suites; "verify-pending" is never allow; TLS has no plain fallback in C1 and above |
| Physical access to the SD card | Token and keys readable | Out of scope before C4 (T3, T4); owner anchors in local state are visible, secrets stay mode 0600 |

By configuration: **C0** may keep a documented development token; **C1** needs TLS, claim, per-device
keys and leases; **C2** adds the browser reduction, remote opt-in discipline, and the full audit log;
**C3** is the same decision with no outbound call and time handled by owner-signed records;
**C4** seals the unit key and the log.

## 15. Dependencies and phasing

**BLOCKER: there is no Rust verifier for the KSA statement bytes.** The only mofn verifier is the
Python prototype. Weft's port to the mofn byte format (its ADR-0014) is accepted but not done: its
wire dependency is still on the older profile and its own tests still check the old signing label.
Trillium Base needs a Rust verifier and evaluator (and, for Secure Enclave keys, suite 2).

**What Weft reports (review of this pull request).** ADR-0014 was accepted on 2026-11-18, but the
port has **no schedule**; when it happens is the owner's call. `crates/weft-eval` (`verify.rs`,
`attr.rs`, `bundle.rs`, `forms.rs`, `schema.rs`) runs on the old `fksa-wire` profile. Its siblings
are `weft-core`, `weft-keystore`, `weft-forms`, `weft-link`, `weft-transport` and `weft-cli`. The
natural boundary is a **verify-and-evaluate crate that depends only on KSA-CBOR and the crypto
libraries**, which `tbased` would then depend on. The Weft licence is still open
(`LicenseRef-Weft-TBD`), so **do not assume it is compatible with this project's
GPL-3.0-or-later or commercial terms**. Options: wait for the Weft port and depend on that crate;
fund a shared crate with the KSA owners; or implement a minimal verifier here against the published
vectors, which risks divergence and is not recommended. Until then, **phases 0 and 1 do not need
it.**

Each phase is a set of repeatable Rust routines with tests, never a shell script on a unit.

| Phase | Delivers | Closes | Needs |
| --- | --- | --- | --- |
| **0. One check point** | The typed route table and `authz::decide`; roles and actions; per-device keys or tokens, listed and revocable; capability manifest endpoint; the console and the app render from it; test that fails on any unclassified route | A3, S7; part of H3 (no more one-token root) | Nothing external |
| **1. Channel** | TLS with the unit key; pinned in app and command line; claim ceremony; no token in URLs; the shared token retired | N1 to N3, N5, N8, H1, H2 | Browser certificate decision |
| **2. KSA evaluation** | Console vocabulary; the evaluator trait gets the KSA implementation; leases; login presentation; session keys; onboarding key | A3, A7 (with sandboxing) | Rust verifier; suite 1 vectors |
| **3. Secure Enclave and iOS app** | Suite 2; device keys on iPhone and iPad; step-up; Keychain probe | N5, A3 | Suite 2 specified; app work |
| **4. Agents, hubs, audit** | Agent leases; peer enrollment; signed hash-chained audit; delegation revocation | G2, G4, G6, P7 | Delegation revocation in the engine |
| **5. C4** | Sealed unit key and log; anti-rollback | T2, T3, T6 | Hardware roadmap |

In parallel and independent of this document: the sandboxing of `tbased` and the helpers (P1, A6, A7,
gap H3) is what keeps an authorization bug from being a root compromise. Authorization does not
replace it.

Test plan (all Rust, in CI): route-classification test; published KSA vectors through the evaluator;
negative vectors for widening, depth, expiry and bad signatures; replay and wrong-audience tests;
time-source and uncertainty edge tests; a fuzz target for the presentation parser; WebSocket
lease-expiry test; a test that no handler reads a token from a URL.

## 16. Open questions

### Owner decisions (not for the other projects)

1. **Browser trust** (8.3): private CA profile, public name, or reduced browser profile?
2. **Software fallback for device keys** until suite 2 exists: accept Ed25519 in the Keychain on iOS
   for an interim, or block the app role until Secure Enclave keys work?
3. **Passkeys for browsers** need a WebAuthn suite: approve the work?
4. **Anchor shape** (7.2): option A, B or C?
5. **Lease lengths** (11.1) and whether any role must be longer for events without owner contact.
6. **Which actions require a present human** (step-up) and whether two owner devices are ever required.
7. **Is the shared token ever acceptable** outside C0 after claim?
8. **Remote access**: is any remote exposure wanted at all, and over what?
9. The agent-governance items of the assurance document that become tooling here and which stay
   process.
10. **Rust verifier source and schedule**: wait for the Weft port (no schedule today), fund a shared
    crate, or build a minimal verifier here. The Weft licence is open (`LicenseRef-Weft-TBD`), so
    compatibility with this project's GPL-3.0-or-later or commercial terms must be confirmed before
    `tbased` depends on it.
11. **Shared wallet on iOS**: a shared wallet across apps, or one Secure Enclave device key per app
    attested by the owner (Weft's opinion and the default here)?
12. **Keychain probe packaging**: split Weft's Keychain health probe out of `WeftCrypto` into a
    reusable package, or copy the idea here?

### For KSA (Key-centric Semantic Assertions)

1. **Suite 2** (`p256-cbor-sha256`): specify it. Is **low-S required** (Secure Enclave returns either; the
   verifier must reject or normalise)? Is **deterministic signing a MUST**, or are hedged signatures
   allowed (the Secure Enclave cannot do deterministic)? Which wins in **V3 when both a stored key and
   a `pub` field are present**?
2. **A WebAuthn signing input.** A WebAuthn signature is over authenticator data and the hash of
   client data, not over the statement's signed bytes. Is that a separate suite code, and how does a
   verifier bind it to a statement?
3. **The console vocabulary**: review the `console-role` and `console-action` definitions and the
   delegation settings for each value; is a profile (not a mofn target domain) the right home, given
   MD-1 limits targets to two?
4. **Admin as a role or as a trust?** The strawman makes it a delegation of grant authority, not a
   role value.
5. **Anchor as a community**: is ADR-0009 usable as the unit's anchor with threshold 1 and with
   threshold k for step-up? What is its revocation story for a lost device (a steward revokes its own
   enrollment)?
6. **Unit scope in a grant.** Statements have no audience field; audience belongs to the
   presentation. Is the unit binding then the unit's own anchors and local policy, or a new
   attribute (which would be [proposed]), for example an attribute range over unit kids?
7. **Renewal.** There is no supersede for attestations, so renewal means the speaker revokes its own
   earlier grant and attests again with a later valid.not-on-or-after, or the grant simply
   expires. Can a renewer key be delegated the narrow right to do exactly that (revoke-own and
   re-attest) and nothing more? Revoking is by the statement's speaker, so a renewer could not
   revoke the owner's statement; does renewal therefore need the renewer's own grants?
8. **Time**: add the time-source and uncertainty record and how it interacts with `issued` and the
   evaluator's `at`; define fail-closed rules at a boundary.
9. **Revocation under partition**; the **time floor**; **kid truncation**; **suite downgrade**: which
   have a specification position, and what should an evaluator report when it cannot know?
10. **Verdict shape**: the unit needs admit, deny, or an unknown for verify-pending. Is the neutral
    "not evaluated" (SPEC-0004 §10.4) the right answer for that case, mapped to deny for access,
    and which reason code from the closed registry (§14.2) accompanies it?
11. **Audit record type** (13): is a hash-chained log of decisions in scope as KSA attestations?
12. **Presentation and login protocol** (8.1): proof-of-possession binding to the unit kid and nonce,
    a session-key presentation, and request-signing (8.2) need a specification and vectors.
13. **Foreign credentials**: confirm that a passkey or an X.509 certificate is a foreign identity
    claim (R-I-05) imported into the key store (SPEC-0002 §10 item 2), never a principal, and that
    a trusted key's `attestation` about it is evidence. For a P-256 key with no suite 2, is the
    SPKI SHA-256 as a digest value the right interim identifier?

### For Weft (implements KSA; ships the Apple app)

Weft reviewed this document at 124aac3. Its answers are recorded below; the questions that remain
are listed after them.

**Answers received**

1. **Rust verifier and evaluator.** ADR-0014 was accepted on 2026-11-18, but the port has no
   schedule (the owner's call). @crates/weft-eval@ (@verify.rs@, @attr.rs@, @bundle.rs@, @forms.rs@,
   @schema.rs@) runs on the old @fksa-wire@ profile; siblings are @weft-core@, @weft-keystore@,
   @weft-forms@, @weft-link@, @weft-transport@ and @weft-cli@. Natural boundary: a
   verify-and-evaluate crate depending only on KSA-CBOR and the crypto libraries, which @tbased@
   would depend on. The licence is open (@LicenseRef-Weft-TBD@), so GPL-3.0-or-later compatibility
   must not be assumed (owner decision 10).
2. **iOS.** Do not embed WeftKit as a whole; the reusable libraries are @WeftKSA@, @WeftCBOR@ and
   @WeftCrypto@ (SwiftPM, self-contained). Secure Enclave keys never leave the device, and a
   Keychain access group shares references only between apps from the same team. Weft's opinion:
   each app gets its own Secure Enclave device key, attested by the owner with device-of; a shared
   wallet is the owner's choice, not a default.
3. **QR.** The current key card is a Weft-specific @weft://@ URL read with VisionKit, not yet a KSA
   @self@ statement. Once it is, one ceremony can serve both apps. Fingerprint compare is not
   verified, so it is not cited as shipped.
4. **Keychain probe.** It lives in @WeftCrypto@. It is not packaged today; splitting it out is the
   owner's call.
5. **Leases, clock skew, partitions, split-brain and kid truncation.** None are handled in the
   shipped app; the only expiry is server-side Firestore TTL.
6. **Browser.** There is no browser client or browser key.
7. **API shape.** @weft-eval@ returns per-check reasons plus a @decision_digest@. ADR-0012 specifies
   admit, deny or indeterminate, and the current struct is unverified. The console should consume
   verdict, reasons and decision digest, treated as the old profile until the port.
8. **Relay-node enrollment.** There is no worked flow (F-OPS-01 is one outline row). Section 7.5
   would be the first worked version, which Weft could then adopt.

**Remaining questions**

1. When the key card becomes a KSA @self@ statement, will Weft publish its format so Trillium can
   share the ceremony (7.1 to 7.4)?
2. Will the verify-and-evaluate crate be published as a separate crate, and what licence will it
   carry?
3. Does the current @weft-eval@ result carry the same reason codes as the mofn closed registry
   (SPEC-0004 §14.2), or does it need a mapping?
4. For the iOS app: how does a device key attest to the owner's key (device-of) in a form the unit
   evaluates, and what does the unit check?

### For USF Provenance (the mofn research project)

1. **Delegation revocation**: when is revocation enforced on delegation paths and attestations (the
   tracked requirement), and what is the interim recommendation for relying parties?
2. **Audit log**: a signed, append-only log of verdicts is not specified. Would the project take it as
   a requirement or a profile, using the six-line verdict as the record?
3. **Anchors on an unattended unit**: anchors must be accepted by a human-controlled persona. Does a
   physical claim at the device count, and how should the verdict show how an anchor was accepted?
4. **Agent personas**: W-15 forbids an agent root by default, and a device or agent persona cannot
   accept anchors by default, but controller is a self-claim. For an
   unattended unit, is "the owner never delegates to an agent key" sufficient, or should the evaluator
   treat self-claimed agent keys specially?
5. **Time-limited assertions and a richer vocabulary**: the owner has asked for both. Does the console
   vocabulary (typed ranges plus validity) satisfy that, or does it need more than "A says B has C"?
6. **Threshold subjects for step-up**: confirm k-of-n subjects can be asked at request time, and the
   work bound for that on a Pi-class device.
7. **Importing foreign objects**: ARCH-0001 R-I-02 says imports "SHALL NOT require" anchoring; the
   stronger rule (imports never become native anchors) is in SPEC-0004 §4.3 and §4.4. Confirm that
   the stronger rule applies to a passkey or an app-attestation object, so they are evidence only,
   and that acceptance of a mapping needs a person or organisation, or a recorded policy
   (SPEC-0004 §4.4).
8. **Test vectors** for a console profile: will the project publish vectors we can run in CI (a profile
   is not a third target domain), or should this project own them?

### Internal (Trillium Base)

- Which route families need finer actions than section 5.1?
- Where the unit key lives before C4, and how a unit with a lost key is re-claimed.
- Whether per-request signing is needed for read-only GETs, and the cost on a Pi under audio load
  (verification work must never run on a real-time thread).
- Backward compatibility for paired clients holding the shared token, and the cutover plan.
- The recovery page and the SSH switch: which actions remain physical-only.
