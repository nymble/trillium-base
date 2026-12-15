<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->

# Trust in audio files: safety, integrity, provenance and rights

Position paper, draft for review. Written 2026-12-14 against `main` at b9d1d2c.
It answers three questions: how do we get "trust" in audio files, what are we
looking for, and where does C2PA fit? It also explains the gap "untrusted media
files go straight into the C audio libraries" (H8 in the hostile-network
assurance draft, PR #26). Revised the same day to fold in the KSA
position on audio-file trust (section 6.5), and again to apply the Weft
review (section 6.6), and again to apply the KSA and USF Provenance
reviews (sections 6.7 and 6.8). No code changes are proposed in this pull request;
the plan in section 8 is for later, separately reviewed work.

Related: [library](../library.md), [music](../music.md),
[spoken player](../spoken-player.md), [security](../security.md),
[assurance index](README.md).

## 1. Summary

"Trust" in an audio file is not one property. Four separate questions get mixed
together, and each needs its own evidence:

| Kind of trust | Question | Evidence that answers it | Can it be proven by a signature? |
| --- | --- | --- | --- |
| **Safety** | Can this file harm the unit when it is parsed, tagged, decoded or played? | Our own checks: format allow-list, structural validation, limits, sandboxed parsing and decoding | No. A signature says who sent the bytes, not that the bytes are safe. A trusted publisher can still ship a file that crashes a decoder. |
| **Integrity** | Are these the same bytes we ingested, or the bytes the publisher released? | SHA-256 per file, signed library manifests, verification on read | Yes, for exact bytes |
| **Provenance and authenticity** | Who made, recorded or published it, and what has been done to it since? | C2PA manifests, publisher signatures, KSA signed statements, fingerprints matched to a catalog | Only as a *claim by a key*. A signature proves who said it, not that what they said is true. |
| **Rights** | May we keep, play, copy or redistribute it? | Licence recorded from the source (`dc.rights`), never guessed | No. Rights are recorded, not computed. |

Short answers:

- **How we get trust:** we cannot get it from the file alone. We build it from
  checks we run ourselves (safety), hashes we record ourselves (integrity), and
  signed statements from keys we have chosen to accept in a context
  (provenance). Each is recorded separately, so a strong result in one is never
  shown as trust in another.
- **What we look for:** at ingest, that the file is what its extension says,
  is structurally sane and within limits, decodes without error in a confined
  process, and matches its hash. Separately, whether it carries a signed
  provenance statement, and who signed it.
- **Where C2PA fits:** C2PA is the interoperability format for provenance. It
  is how provenance travels with an audio file to and from ordinary tools. It
  does not help with safety, and it says nothing about most music in the wild,
  which carries no manifest. Inside Trillium Base, authority over what is
  accepted, and attestations about our own captures, are better expressed as
  KSA signed statements, with C2PA signers recorded as external identities and
  accepted by the owner per context, rather
  than trusted through the official C2PA trust list by default.
  The KSA, Weft and USF Provenance inputs point the same way, not yet
  decided (sections 6.4 to 6.6).


## 2. "Data is not separate from code?": why media files are an attack surface

Yes, for a file format, data and code are not separate in the way the question
suggests. A decoder is a program whose control flow is driven by the bytes it
reads. Headers hold lengths, counts, offsets, sample rates and table sizes.
The decoder uses those numbers to allocate buffers, index arrays and jump
between chunks. If a crafted file makes a length larger than the buffer, a
count wrap around, or an offset point outside the file, the decoder can read or
write memory it should not. In a memory-unsafe language (C and C++) that can
mean a crash at best and code execution inside the decoder process at worst.
Metadata is parsed the same way: ID3v2 frames, Vorbis comments, MP4 atoms,
RIFF chunks and embedded cover images are all structured input to a parser.

So "the file is only data" is true of the audio samples themselves, but the
container around them is closer to a small program for the parser. That is why
media decoders are a long-standing source of vulnerabilities, and why the
assurance draft lists "hostile soundfont, sample, audio file or image reaches a
C decoder" as an open attack path.

Where this happens in Trillium Base today:

| Path | Code | Language | Notes |
| --- | --- | --- | --- |
| Music playback | MPD, a separate process driven over a private UNIX socket; it decodes with the C libraries it was built with (for example libFLAC, libsndfile, FFmpeg/libavcodec, mpg123-class MP3 decoders, depending on the Debian build) | C / C++ | Not sandboxed today; runs as the service user |
| Spoken word playback | `symphonia` (MP3, AAC-LC, ALAC, FLAC, Vorbis, WAV), `opus-rs` + `ogg` | Rust | Memory-safe, but still in the `tbased` process |
| Tag and cover reading at scan | `lofty` (tags), `image` (JPEG, PNG thumbnails) | Rust | Memory-safe, but in the `tbased` process, and it parses every file at scan time |
| Synth samples | `claxon` (FLAC), SFZ text | Rust | SFZ files reference other files by path |
| Recordings made on the unit | WAV, written from `pw-cat --record` capture | n/a | Written by the unit itself |

Files arrive from attached drives, LAN shares (SMB, NFS, rsync over SSH),
internet pack installs, and other users. The music index accepts files by
extension: `flac mp3 ogg oga opus m4a mp4 aac wav aif aiff wv ape mpc`
(`tbase-music/src/tags.rs`). The scan does not follow symlinks and has a depth
limit, which is good, but nothing yet checks that the content matches the
extension before a parser reads it.

**Can we fix it? Yes, and yes, set up a process to inspect.** Memory safety
helps but is not enough: a safe parser can still be made to allocate huge
amounts of memory, loop for a long time, or panic, and C libraries will stay
in the music path for some time. The reliable approach is defence in depth:
narrow what is accepted, check structure before parsing, parse and decode in a
confined process that can crash without taking anything else down, and record
what was checked. Section 4 and section 8 give the details.

## 3. Current state, briefly

- Manifests (`tbase.manifest/v1`) already carry a SHA-256 per file, and
  `lib verify` re-hashes against them ([library](../library.md)). Integrity is
  partly there for packs and mirrors. The manifests themselves are not signed.
- Licences are recorded, never guessed; unknown is `LicenseRef-unknown`.
- MusicBrainz IDs in tags are read (`mb_artist`, `mb_album_artist`) and used
  for grouping. They are unsigned tags: anyone can write any ID.
- Network roots have a `trust` field (`image`, `owned`, `home`, `venue`,
  `public`) that describes the source, not the file.
- No C2PA reading or writing exists.

## 4. Safety: the file cannot harm the system

Threats to look for:

| Threat | Example | Check |
| --- | --- | --- |
| Malformed container | Bad chunk lengths, truncated frames, huge declared sizes | Structural validation before any decoder sees the file |
| Decoder bug | Heap overflow in a C decoder triggered by crafted frames | Decode only in a sandboxed process; keep decoder libraries patched; prefer memory-safe decoders |
| Wrong type ("polyglot") | A file named `.flac` that is really something else, or valid as two formats | Detect type from magic bytes; require it to match the extension; reject files valid as more than one type where detectable |
| Metadata and embedded art attacks | Oversized ID3 frames, deeply nested or huge cover images ("pixel bombs"), tag text with control or bidi characters | Size and count limits on tags and pictures; decode art only in the sandbox with pixel limits; filter text for display |
| Oversized or endless files | Multi-gigabyte files, streams that never end | Per-file size limits, decode-time and output-duration limits |
| Archives | Zip bombs, path traversal (`../`), symlinks in packs | Unpack in the sandbox with limits on total size, ratio, file count and depth; refuse absolute paths, `..` and links |
| Resource exhaustion | Files that decode very slowly | CPU time and memory limits per probe; quarantine on timeout |
| Sample and soundfont references | SFZ `sample=` paths pointing outside the pack | Resolve and confine references to the pack folder |

Mitigations, in order of the ingest pipeline:

1. **Quarantine.** New files land in a staging area that no player reads.
   Nothing is indexed or playable until it passes.
2. **Allow-list by content.** Detect the format from its magic bytes, compare
   with the extension, and accept only formats a player on this unit supports.
   Formats we index but cannot play (or do not need) stay out.
3. **Structural validation and limits.** A small, strict, memory-safe header
   walk per format: chunk and frame sizes are consistent with the file size,
   declared durations are plausible, tags and embedded pictures are under
   limits. This runs in the sandbox too, because it is still parsing.
4. **Sandboxed probe and decode.** A separate helper process does the probe,
   tag read, art decode and a full test decode. It runs with no network, a
   read-only view of the one file, no access to the library, and limits on
   memory, CPU, file size and processes (systemd `DynamicUser`,
   `PrivateNetwork`, `ProtectSystem=strict`, `MemoryMax`, `CPUQuota`,
   seccomp filter; or a Landlock sandbox applied by the helper itself). A crash
   or timeout quarantines the file and is logged. Per the project rule, this
   is a repeatable Rust routine in the codebase (a `trillium-base lib inspect`
   style subcommand and library code), not a shell script on the unit.
5. **Transcode on ingest, optionally.** Decoding once in the sandbox and
   writing a canonical copy (for example FLAC or WAV) means players only ever
   open files the unit itself wrote. This is strong, but it changes bytes, so
   the original is kept with its own hash and provenance, and the canonical
   copy is recorded as derived. It costs storage and time, and it is not
   suitable for bit-perfect playback of the original. Proposal: optional per
   root, default on for `public` and `venue` sources, off for `owned`.
6. **Keep players confined as well.** Even after ingest, MPD and the tag and
   art readers should run with reduced privileges, because files can change on
   disk after ingest (a writable share, a drive edited elsewhere).

A signature never replaces these steps. A C2PA-signed or KSA-attested file
still goes through the same safety pipeline.

## 5. Integrity: the bytes have not changed since ingest

- Record SHA-256 of every file at ingest, with size and modification time, in
  the per-file record (section 9). Packs already do this in `files.tsv`.
- Sign the library manifests with a unit or owner key, so a manifest cannot be
  edited quietly on a drive or share. Which key, and how it is delegated, is a
  question for the identity and access design.
- Verify on read or on a schedule (`lib verify`), and show drift in the
  console. A changed file goes back to quarantine and through safety checks
  again.
- Integrity binds to exact bytes. Retagging, adding cover art or embedding a
  C2PA manifest changes the file hash, which is expected; record it as a new
  version with the old hash kept.

## 6. Provenance and authenticity: who made it and what happened to it

### 6.1 C2PA in depth

**What it is.** C2PA (Coalition for Content Provenance and Authenticity)
defines Content Credentials: a signed *manifest store* attached to an asset.
A manifest holds *assertions* (actions such as created, edited, transcoded;
ingredients; metadata; content bindings), a *claim* that lists their hashes,
and a COSE signature over the claim with an X.509 certificate chain. A *hard
binding* is a cryptographic hash of the asset's bytes (excluding the manifest),
so any change to the content breaks it. The current specification is **2.5
(October 2026)**; 2.4 was April 2026 and 2.2 May 2025. 2.5 added embedding for
Standard MIDI files, Ogg Vorbis carriage details and other formats, allowed
ML-DSA post-quantum signatures, and added trust-list snapshot identifiers.
[C2PA 2.5 specification](https://spec.c2pa.org/specifications/specifications/2.5/specs/C2PA_Specification.html),
[specifications index](https://spec.c2pa.org/specifications/).

**Audio format support (specification 2.5, Appendix A):**

| Format | How the manifest is embedded | In the Rust SDK? |
| --- | --- | --- |
| MP3 | ID3v2 tag: a General Encapsulated Object (GEOB) frame, MIME type for JUMBF (`application/c2pa`) | Yes (`mp3`) |
| FLAC | Same method: a GEOB frame in an ID3v2 tag placed before the `fLaC` stream. Native FLAC metadata blocks are listed as "being considered" | Yes (`flac`) |
| WAV and BWF | RIFF chunk with ID `C2PA`, last sub-chunk of the RIFF chunk | Yes (`wav`) |
| AIFF | Listed among formats added in 2.0, but not named in the 2.5 supported-formats table; treat as unconfirmed | Not listed |
| M4A / MP4 (AAC, ALAC) | BMFF `uuid` box | Yes (`m4a`, `mp4`) |
| Ogg Vorbis | Own logical bitstream whose first packet starts with `\x00c2pa` | Not listed |
| Opus (in Ogg) | Not named separately in the supported-formats table | Not listed |
| Standard MIDI | New in 2.5 (sequencer-specific event) | Not checked |
| Anything else (`wv`, `ape`, `mpc`) | No embedding defined; external manifest (sidecar `.c2pa`) only | Sidecar `.c2pa` yes |

Sources: [2.5 Appendix A](https://spec.c2pa.org/specifications/specifications/2.5/specs/C2PA_Specification.html),
[c2pa-rs supported formats](https://github.com/contentauth/c2pa-rs/blob/main/docs/supported-formats.md),
[c2pa-rs FLAC notes](https://github.com/contentauth/c2pa-rs/blob/main/docs/formats/flac.md).

So the formats that matter most for this library (FLAC, MP3, WAV, M4A) are
covered by both the specification and the SDK. Ogg Vorbis, Opus, AIFF and the
lossless oddities are not covered by the SDK today.

**The Rust SDK (c2pa-rs).** [contentauth/c2pa-rs](https://github.com/contentauth/c2pa-rs)
is dual-licensed MIT OR Apache-2.0. The latest release seen is c2pa v0.92.8
(2026-12-11). Points for Trillium Base:

- **aarch64:** yes. Releases publish `aarch64-unknown-linux-gnu` builds, and
  Ubuntu ARM (aarch64 Linux) is a Tier 1B configuration, tested for every
  versioned release ([support tiers](https://github.com/contentauth/c2pa-rs/blob/main/docs/support-tiers.md),
  [usage](https://github.com/contentauth/c2pa-rs/blob/main/docs/usage.md)).
- **Rust version:** the SDK requires Rust 1.96.0 or newer. Trillium Base
  declares MSRV 1.82, so adopting the SDK means raising the MSRV or keeping
  C2PA in a separate helper binary built with a newer toolchain.
- **Crypto backend:** the default feature uses OpenSSL (vendored option);
  `rust_native_crypto` avoids OpenSSL.
- **Untrusted input:** the SDK is a parser for attacker-controlled bytes (JUMBF,
  CBOR, X.509, and the container around them). It must run inside the same
  sandboxed inspector as the decoders, never in `tbased`. Its format detection
  trusts the file extension first, which is one more reason to check type by
  content ourselves.
- **Remote manifests:** manifests can live outside the file and be fetched by
  URL. On a hostile network that is an outbound fetch driven by the file.
  Remote fetch should be off by default; if allowed, only over HTTPS to an
  allow-listed host, and never in C2 or C3 profiles.

**Signing certificates and trust lists.** A claim is signed with an X.509
certificate, normally with the `c2pa-kp-claimSigning` extended key usage.
Validators decide trust by building a chain to a trust anchor. The
specification names a default **C2PA Trust List** and a **C2PA TSA Trust
List** (for timestamp authorities), and says a validator should also let users
configure their own anchors ([2.5 section 13.4](https://spec.c2pa.org/specifications/specifications/2.5/specs/C2PA_Specification.html);
list published at [c2pa-org/conformance-public](https://github.com/c2pa-org/conformance-public/tree/main/trust-list)).
On 2026-12-14 the published list held 34 certificates from 21 organisations,
mostly device makers, software vendors and certificate authorities. In
practice this means "trusted" in C2PA tools usually means "signed by a product
from an organisation on that list". A self-signed or privately issued
certificate verifies cryptographically but shows as untrusted or
"unrecognized" in those tools.

**Soft bindings and watermarks.** A manifest can be stripped by re-encoding,
retagging or a tool that rewrites the file. *Soft bindings* are content
fingerprints or invisible watermarks that survive such changes and can be used
to look up the manifest in a repository ([2.5 sections 9.3 and 12.2.3](https://spec.c2pa.org/specifications/specifications/2.5/specs/C2PA_Specification.html)).
The [soft binding algorithm list](https://github.com/c2pa-org/softbinding-algorithm-list)
includes audio entries, among them Chromaprint
(`com.originalpictures.chromaprint.1`), audfprint, AudioSeal-based watermarks
and vendor watermarks. Soft bindings are not statistically unique and must not
be used as hard bindings. The [music guidance](https://spec.c2pa.org/specifications/specifications/2.4/music/guidance_applying_content_credential_music_assets.html)
treats soft binding as optional.

**Music guidance.** C2PA publishes *Applying Content Credentials to Music
Assets* (from 2.4). It covers actions and `digitalSourceType` (for example
`digitalCapture` for a recording, `digitalCreation` for a synth part,
`trainedAlgorithmicMedia` for generative AI), ingredients for stems and
samples, AI disclosure, and CAWG identity assertions for naming people or
organisations. It states plainly that Content Credentials "do not make
judgments about ... copyright status, ownership ... or the extent of AI use"
and are "claims" recorded by the signer.

**Reality check.** Almost no music in circulation carries C2PA today. Labels
and stores do not deliver signed FLACs or MP3s as a rule, and manifests are
easily lost in ripping, tagging and transcoding. Some AI music generators have
started adding them, but that is new and narrow. So for the existing library,
the normal result of a C2PA check will be "no manifest", and that must be
shown as *unknown provenance*, never as a warning or as suspicion. C2PA's
value for Trillium Base is mostly forward-looking: files we create and export,
and files from publishers that begin to sign.

### 6.2 Trillium Base as a signer

The unit creates audio itself, and that is where provenance can start:

| What the unit creates | Suggested C2PA action and source type | Suggested KSA capture attestation |
| --- | --- | --- |
| Recordings from the measurement mic (UMIK-1) or the USB mic (Blue Yeti Nano) | `c2pa.created`, `digitalCapture` | Statement by the unit's capture key: file hash, input device (by USB vendor/product and device key if any), sample rate and format, start and end time, unit identity |
| Synth output rendered to a file | `c2pa.created`, `digitalCreation` | Statement: output hash, preset or scene hash, synth version |
| Canonical copies from transcode-on-ingest | `c2pa.transcoded`, ingredient = original with its hash | Statement: original hash, derived hash, tool and version |
| Exports to other systems | Keep existing manifests as ingredients and add our own | Detached KSA statement covering both the exported asset hash and its C2PA manifest hash (Weft proposal, section 6.6) |

Design points:

- Keys: separate keys for capture, ingest, library manifest and C2PA export,
  each delegated by the owner with a short lease, no admin authority and no
  `may-delegate` (sections 6.6 to 6.8). Do not put personal names in
  manifests.
- Timestamps depend on the clock. On a hostile network NTP is unauthenticated
  (gap H5), so a timestamp is only as good as the time source; record the time
  source with it. See the Weft time proposal in section 6.6.
- Embedding a manifest changes the file, so for captures our own SHA-256
  record, and the KSA capture statement, are taken after embedding (Weft
  proposal). A sidecar manifest is an option when the original bytes must stay
  untouched (for example bit-perfect masters).
- Recordings are masters until filed ([library](../library.md)); their
  provenance record should travel with them to the archive.

### 6.3 Alternatives and complements

| Method | What it tells us | Limits |
| --- | --- | --- |
| **SHA-256** | Exact bytes | Any change breaks it; says nothing about origin |
| **Chromaprint / AcoustID** ([AcoustID web service](https://acoustid.org/webservice)) | An acoustic fingerprint of the decoded audio; lookup can suggest which recording it is | Identification, not authentication; needs a network lookup unless we keep a local database; collisions and edits are possible |
| **MusicBrainz IDs** ([MBID](https://musicbrainz.org/doc/MusicBrainz_Identifier)) | Catalog identity of recording, release, artist | Unsigned tags written by whoever tagged the file; useful for grouping, not trust |
| **Publisher signatures** | A label, archive or pack publisher signs a manifest of hashes (as the pack index is signed today) | Needs the publisher's key delivered and accepted out of band |
| **KSA signed statements** | A key states something about a file hash: origin, capture, custody, licence, approval. Delegations say which keys may state what, within a scope. Trust starts from anchors chosen per context | Needs our own key and context setup; not understood by outside tools |
| **C2PA** | Standard, embedded, tool-readable provenance with edit history | Global trust list model; fixed vocabulary; rare in music today |

### 6.4 Positions from the other projects (drafts)

These are current draft positions or opinions passed on for this paper, not
decisions.

- **USF Provenance (draft).** C2PA is an external format to import or wrap, not
  the core (PLAN-0002 line 86, which notes that C2PA's vocabulary is fixed in
  the specification and unknown assertions are opaque). Importing a C2PA
  manifest or X.509 chain SHALL NOT make it a native trust anchor (ARCH-0001
  R-I-02). There is no global trust list: trust is judged per context against
  local anchors (SPEC-0004: "There is no global root, no default trust list").
  The project has no audio-specific position yet. Its suggestion: use C2PA for
  interoperability on exported audio, use KSA statements for console authority
  and capture attestations, and map a C2PA signer into a context rather than
  trusting it through the official C2PA trust list by default.
  Sources: [m-of-n/mofn PLAN-0002](https://github.com/m-of-n/mofn/blob/main/project/PLAN-0002-product-spec.md),
  [ARCH-0001](https://github.com/m-of-n/mofn/blob/main/spec/ARCH-0001-authorization-attestation.md),
  [SPEC-0004](https://github.com/m-of-n/mofn/blob/main/spec/SPEC-0004-ksa-trust-evaluation.md),
  research notes
  [0002-wallets](https://github.com/m-of-n/mofn/tree/main/research/0002-wallets) and
  [0004-uptake-and-applications](https://github.com/m-of-n/mofn/tree/main/research/0004-uptake-and-applications).
  Its later review adds: ARCH-0001 §2.3.3 marks AI media provenance as not
  scoped; PLAN-0002 §4.3 puts X.509 import out of scope; R-I-01 has no C2PA
  row. R-I-02 says import SHALL NOT *require* the foreign object to become a
  native trust anchor; the stronger rule on anchors is in SPEC-0004 §4.3 and
  §4.4. Only ADR-0003, ADR-0004 and ADR-0005 are accepted; SPEC-0001 to
  SPEC-0005 are drafts.
- **Weft (opinion, undecided).** Use both: C2PA where media leaves the system
  and needs ordinary tooling; KSA for who is trusted to vouch for it. Bind
  them either with a KSA statement over the C2PA manifest hash, or by
  publishing the C2PA signing key through KSA `key-publish`. Weft suggests USF
  Provenance lead on this. Also: put expiry, scope and audience inside signed
  statements.
  *(KSA review: statements have no `audience` field. Expiry is
  `valid.not-on-or-after`, scope is a `trust` range, and audience belongs
  to the presentation.)*

This paper treats both as the working proposal: **KSA inside, C2PA at the
boundary.** A C2PA result is stored as imported evidence with its signer
certificate and validation details. It becomes "accepted provenance" only when
the owner has accepted that signer for the current context.

### 6.5 KSA position on audio-file trust, and how it fits

The KSA position arrived after the first draft. It is a draft for review,
tagged **[core]** (in the mofn draft SPEC-0002 to SPEC-0005 at mofn `main`
2756ca8; these specs are drafts, SPEC-0002 is v0.12.1, and only ADR-0003 to
ADR-0005 are accepted) and **[proposed]** (new, not accepted). The tags are
kept here.

**What KSA says C2PA 2.5 gives.** A signed claim with assertions in a JUMBF
manifest; COSE claim signatures; the signer identified by an X.509 chain, with
RSA, ECDSA, Ed25519 and ML-DSA allowed. A hard binding hashes the asset's bytes
with stated exclusions, so it matches only that exact file. Audio embedding:
MP3 and FLAC through an ID3 GEOB frame, WAV and BWF through a `C2PA` RIFF
chunk, M4A through BMFF, and Ogg Vorbis. Ingredients record edit history.
Soft bindings (fingerprints or watermarks) let a validator find a stripped
manifest in a repository. Trust comes from the C2PA Trust List plus a
validator's own configured anchors, with timestamps and revocation.

**What KSA says C2PA does not give.** Key-centric local policy: trust is a
certificate chain, even though a validator can add anchors, and there is no
scoped delegation, no threshold, and no "trusted about this kind of claim, in
this range". It is not designed for keys with no certificate authority. Third
parties can add update or external manifests, but each is a claim-generator
signature with its own certificate and hard binding. There is no model for
statements about holdings, or for drifting and conflicting metadata as
first-class records. C2PA does not judge ownership or licensing.

**Where KSA fits.** **[core]** (draft specs) Detached `attestation`
statements target a file by digest `[2, sha-256, bytes]`, or a description
target `[6, type-ref, value]`. Anyone can make one, and the relying party's
anchors decide whose count, per attribute range. A library is a key. The
`holdings`, `volume` and `edition-ref` types come from a media `define`
that is **[proposed]**.

**KSA recommendation.** **[proposed]**
1. Verify a C2PA manifest when ingesting and keep its result as evidence.
   *(The original wording here proposed publishing the signer's certificate
   as a KSA key. KSA's review withdraws it: a key can publish only its own
   key.)* KSA's review replaces it with: the ingesting library's own key
   signs a `c2pa-verification` attestation about the manifest and signer
   certificate (manifest digest, signer SPKI digest, trust-anchor-set digest,
   verified-at, result). The signer stays an external identity, and accepting
   a signer is a separate owner attestation (section 6.7).
2. Keep KSA statements detached, in sidecars or the store, targeting the file
   digest.
3. Add an optional `audio-essence` description target, a record holding the
   PCM form and a digest of the decoded PCM, so a lossless FLAC to WAV change
   or a tag edit keeps identity (sections 6.7 and below).
4. Embed a KSA reference in C2PA later if wanted. X.509 stays an interchange
   target, never the native model.

**KSA limits.** A re-encode (FLAC to M4A or MP3) breaks every hard binding; the
new file needs its own manifest with the old one as an ingredient, or its own
KSA statements linked by an attestation. Watermarks and fingerprints are not
unique ids: they can fail after transcoding, loudness work or excerpting, can
false-match, and prove nothing alone. They are for recovery, not trust.

#### Reconciliation with the primary sources

| KSA statement | Primary-source finding | Result |
| --- | --- | --- |
| MP3 and FLAC embed through an ID3 GEOB frame | 2.5 Appendix A.3.5: the manifest store is the encapsulated object data of a GEOB frame in an "ID3v2-compatible, compressed audio file (e.g., MP3 or FLAC)". For FLAC the ID3v2 tag sits before the `fLaC` stream; native FLAC blocks are "being considered" | Agree. "ID3 GEOB" and "ID3v2" are the same mechanism: GEOB is a frame type inside an ID3v2 tag. For FLAC this is the non-native, ID3-prefixed form |
| WAV and BWF through a `C2PA` RIFF chunk; M4A through BMFF; Ogg Vorbis | 2.5 Appendix A.3.9 (RIFF), A.5 (BMFF `uuid` box), A.3.7 (Ogg Vorbis) | Agree |
| Hard binding matches only the exact file | 2.5 section 12.2 | Agree |
| Claim signatures are COSE; X.509 signer; RSA, ECDSA, Ed25519, ML-DSA | 2.5 sections 12.3 and 13.2; ML-DSA was added in 2.5 | Agree |
| Trust from the C2PA Trust List and configured anchors | 2.5 section 13.4 also says a validator should let users configure their own anchors | Agree. The spec allows local anchors, but the default model is still a certificate chain to a list |
| A re-encode breaks every hard binding | A hard binding covers bytes. Even a lossless container change or a tag edit changes bytes outside the manifest | Agree, and stronger: lossless conversion and retagging also break hard bindings and our own SHA-256. That is the reason for the `audio-essence` target |
| Watermarks and fingerprints are for recovery, not trust | Soft bindings are defined as not statistically unique and must not be used as hard bindings; the music guidance treats them as optional recovery | Agree |
| C2PA lacks holdings and conflicting metadata as first-class records | C2PA records provenance of one asset and its ingredients, not who holds copies | Agree |

Not in KSA's summary, but relevant: the Rust SDK (c2pa-rs) reads MP3, FLAC, WAV
and M4A but not Ogg Vorbis or Opus today, and needs Rust 1.96 (section 6.1).

#### Notes on the `audio-essence` target [proposed]

- **Record, not bare digest (KSA review).** `audio-essence` is a `record`
  description: `pcm-form` (enum), `rate` and `channels` (integer),
  `bits` (integer), `layout` (enum), `digest` (SHA-256).
- **Canonical PCM form.** A digest of decoded samples only means something if
  every verifier decodes to the same bytes. Form: interleaved signed
  two's-complement little-endian PCM at native rate and depth, samples in
  ceil(bits/8) bytes, channel order named explicitly because containers
  differ. The digest covers samples only, with no metadata and no padding.
  Float PCM and DSD are excluded or get their own form. It needs a SPEC-0003
  definition and falls under the ADR-0002 reopening (USF Provenance).
- **Lossy is excluded.** Lossy formats (MP3, AAC, Opus, Vorbis) do not decode
  to the original samples, and different decoders can give slightly different
  output. The essence target applies to lossless sources and lossless
  conversions only.
- **Safety.** Computing it means decoding untrusted audio, so it is computed in
  the sandboxed inspector (section 4), never in `tbased`.
- **Not a fingerprint.** An essence digest is exact over samples. It survives
  lossless container changes and tag edits, but not resampling, gain changes,
  trimming or lossy encoding. It identifies; it does not authenticate.

#### Where the three inputs point

KSA, Weft and USF Provenance point the same way, not yet decided: **KSA
inside, C2PA at the boundary.** Weft's input is an opinion, and no decision
has been made. C2PA is verified and carried for interoperability, especially on
export. Authority over what is accepted, and statements about our own captures
and holdings, are KSA statements judged against local anchors. A C2PA signer
is imported evidence recorded as an external identity, never a trust anchor
by itself; accepting a signer is a separate owner decision made by a person.

### 6.6 Weft review: corrections and proposals

Weft reviewed this paper at cbe07ea. Its items are marked **Weft proposal** or
**Weft correction**. They are review input, not decisions.

#### Signer mapping (Weft correction, superseded)

Weft pointed out that a library cannot publish someone else's key: under mofn
V8, a `key-publish` or `self` statement whose `this` names a different key
fails the kind rule, and Weft's `ksa-parity-vectors.json` follows this. That
correction stands. Weft's replacement, an attestation by the library's key
about "the signer's key" carrying the extracted public key with its suite, is
**superseded** by the KSA and USF Provenance reviews: the C2PA signer is an
external identity, identified by the SHA-256 of its SubjectPublicKeyInfo, and
never a KSA key. See sections 6.7 and 6.8.

#### Binding (Weft proposal)

- **Exports.** The detached KSA statement covers both the asset hash and the
  C2PA manifest hash, so if one is stripped the other still checks.
- **Captures.** Take the hash after embedding the manifest, because embedding
  changes the file bytes.

#### Keys (Weft proposal, open question 4)

- An owner key delegates a scoped, short-lived capture role to a unit key. The
  unit key gets only the capture and library-manifest domains, with no admin
  authority and no `may-delegate`.
- Bound the damage with validity, not storage: the delegation expires after N
  weeks and the owner re-issues it.
- Storage, in order of preference:
  1. a TPM 2.0 or ATECC608 HAT;
  2. an encrypted keystore with a boot passphrase (no unattended reboot);
  3. a plaintext key on the SD card, only with a very short delegation.
- Rotation: create a new key, the owner delegates to it, then revoke the old
  key with an effective time. Earlier captures stay valid. Core has no
  supersede for attestations: a `revoke` works only on the speaker's own
  statement, so corrections are revoke-own plus re-attest, or short validity
  (KSA review). USF Provenance notes that delegation revocation is not
  enforced (PLAN-0002 §4.1.2).
- Dependencies: if the owner key lives on an iPhone or Mac Secure Enclave, this
  needs KSA suite 2 to be specified. Owner approvals need one LAContext
  (local user authentication) per operation.

#### Time (Weft proposal, open question 8)

The time floor KSA proposes stops only rollback, and it must ratchet only on
the Pi's own log or on authenticated time, never on any statement's `issued`
(KSA and USF Provenance reviews). Add:

- NTS through chrony as the main time source.
- Every statement records its time source and uncertainty: `nts`, `ntp`,
  `rtc` or `none`.
- The Pi 5 battery-backed RTC as the fallback.
- An on-unit hash chain of captures, anchored now and then by an owner-signed
  statement, or by an RFC 3161 timestamp when online. C2PA supports RFC 3161
  timestamps natively.
- Verifiers should prefer the time they first saw a statement over its claimed
  `issued` time when deciding revocation.

### 6.7 KSA review of this paper

KSA reviewed this paper at 803fe90. Summary of its corrections and answers:

**Corrections.**
1. **Signer mapping.** Drop the earlier wording about publishing the signer's
   certificate as a key: a `key-publish` has `this = [1, says]`,
   `kid(body.key) = says`, and is signed by that key (SPEC-0002 §8.2, §10). A
   library cannot publish someone else's key, and an SPKI hash is not a kid.
   Instead, the ingesting library's own key (suite 1) signs an `attestation`
   whose target is the manifest digest `[2, sha-256, ...]` or the file
   digest, carrying a `record` attribute `c2pa-verification`: manifest
   digest, signer SPKI digest (SHA-256 of the DER SubjectPublicKeyInfo),
   trust-anchor-set digest (the list snapshot), `verified-at` (base kind
   `time`) and a result enum. The certificate never becomes a KSA key. The
   signer stays an external identity. Accepting a signer is a separate owner
   attestation about a description target (`c2pa-signer`, SPKI digest) for a
   context. Combining the two is application policy, because the evaluator
   answers one attribute question at a time. Of the two bindings Weft first
   suggested, only the manifest-hash binding works.
2. **Tags.** **[core]** means "in the mofn draft SPEC-0002 to SPEC-0005 at
   2756ca8", not "accepted". SPEC-0002 is `status: draft`, v0.12.1, and
   byte-affecting changes are still allowed in 0.x.
3. **Holdings.** The mechanism is core (`attestation`; description target
   `[6, type-ref, value]`). The `holdings`, `volume` and `edition-ref`
   types come from a media `define` that is **[proposed]**.
4. **No `audience` field.** Statements are closed maps (SPEC-0002 §7.1).
   Expiry is `valid.not-on-or-after`; scope is an attribute range in a
   `trust` statement; audience belongs to the presentation (SPEC-0001 §8.1).
   A per-statement audience would be a new attribute, so **[proposed]**.
5. **References.** Reference a statement by its statement digest, the SHA-256
   of its signed TBS bytes.
6. **`audio-essence`** is a `record` description, not a bare digest (below).
7. **No supersede.** Core has no supersede for attestations. A `revoke` works
   only on the speaker's own statement, takes effect at `not-before` and
   needs `issued`. A corrected verification result is revoke-own plus a new
   attestation, or a short `valid` window.
8. **Time floor.** `issued` is the speaker's own claim (SPEC-0004 §7.2). A
   floor that ratchets on any `issued` lets one forged far-future statement
   expire everything. Ratchet only on the Pi's own log or on authenticated
   time.

**Answers.**
- **Suites.** Ed25519 is suite 1; it needs no new code but needs the key's own
  `key-publish`, and cross-protocol key reuse is discouraged (§13.2). ECDSA
  P-256 is the reserved suite 2, "not yet specified". P-384 and P-521 have no
  suite (3 to 7 are reserved, unassigned). RSA has none and should not get
  one. ML-DSA-65 is suite 8, provisional, with no vectors yet. No code is
  assigned without the owner's sign-off, and provisional is not approval.
- **Minimal vocabulary [proposed]:** `c2pa-verification`, `c2pa-signer`
  (status), `audio-essence`, `derived-from`, `transform`,
  `c2pa-assertion-ref`. A vocabulary is a `define` and needs no registry
  code, but it needs a spec and vectors.
- **`audio-essence` record:** `pcm-form` (enum), `rate` and `channels`
  (integer), `bits` (integer), `layout` (enum), `digest` (SHA-256). Form:
  interleaved signed two's-complement little-endian PCM at native rate and
  depth, samples in ceil(bits/8) bytes, channel order named explicitly.
  Samples only, no metadata, no padding. Float PCM and DSD are excluded or get
  their own form. Lossless sources only. The evaluator does not decode audio,
  so the application computes the description; the simplest binding is an
  ingest-key attestation on the file digest carrying the essence record.
- **Unmapped assertions.** Do not translate them. KSA-CBOR has no tags or
  floats, so C2PA's CBOR cannot be embedded or re-encoded, and no base kind
  holds raw bytes. Use a `record` `c2pa-assertion-ref`: manifest digest,
  JUMBF URI as text, hashed-uri digest. A URI is evidence, never a target
  (SPEC-0002 §7.2). Keep the original manifest bytes outside KSA, matched by
  digest. A `record` type has `delegation` 0 (SPEC-0003 §5.4, SPEC-0004
  §6.3), so only keys an anchor trusts directly can speak it, which suits the
  ingest key.
- **Re-encodes.** The transcoding key attests about the new file digest:
  `derived-from` (a plain `digest` attribute, so ranges and delegation stay
  available) and `transform` (enum plus integers). It is a claim by the
  transcoder. KSA has no inheritance: the source's statements do not carry
  over automatically; policy decides, using the ingredient link and
  `transform`. Check that the C2PA ingredient hash equals the source digest
  and record the result in `c2pa-verification`. For lossless conversions,
  attest both essence digests; equality is then checkable by anyone who can
  decode. Lossy output is never "equal", only "derived".
- **Badges.** "Created on this unit (attested)" comes from an evaluation
  against the owner's anchors. It shows who said it, not that it is true
  (SPEC-0004 §10.4).
- **Key separation.** An online ingest-attestation key that can attest
  "verified" is a high-value target. Use a separate key per role (capture,
  ingest, library manifest), short leases, and expiring verification
  attestations.

### 6.8 USF Provenance review of this paper (drafts, mofn 2756ca8)

**Signer identity.** A key id taken from the certificate works only for
Ed25519 and ML-DSA-65 (ADR-0005 §2, SPEC-0002 §6.2). In the interim, identify
the signer by the SHA-256 of its SubjectPublicKeyInfo, as a digest value
(SPEC-0003 §6 kind 6), not as a principal. A P-256 suite needs an ADR. The
certificate is a foreign identity claim (ARCH-0001 R-I-05, provenance
`x509`, DN labels under an `x509:` namespace); the WP5 mapping spec is not
written. No publishing of the signer's key: use an out-of-band key-store
import plus the R-I-05 mapping.

**Accepting a signer.** The signer cannot be an anchor (SPEC-0002 §13.2). The
context owner makes:
- (a) a name binding, such as `acme-recorder`, with validity, which confers
  no trust (SPEC-0004 §5.3.1); and
- (b) a `trust` statement to the ingest key whose `c2pa-signer` attribute
  ranges over accepted signer digests and scopes types, with
  `not-on-or-after` and no `may-delegate`.

Do not map signers automatically at ingest. Ingest records `valid-unmapped`,
and a person maps the signer (SPEC-0004 §4.4).

**Verification record.** The ingest key makes a detached attestation
targeting the SHA-256 of the relying party's own copy, using **scalar
attributes only**: signer, manifest digest, validation result as an enum,
trust-list digest, action, source type, validation time. No record types,
because SPEC-0003 §6 kind 9 cannot be range-scoped. **Conflict with KSA**,
whose `c2pa-verification` is a `record` (decision D2).

**Failures.** Reason codes are a closed registry (SPEC-0004 §14.2), so there
are no `c2pa-*` reason codes. Use enum values such as `invalid-signature`,
`hard-binding-mismatch` or `chain-untrusted`. With no manifest there is no
statement, and the verdict is "not evaluated" (§10.4), which is our neutral
unknown. Keep unmapped assertions as the manifest digest, the raw bytes and
an unmapped list. (KSA's `c2pa-assertion-ref` keeps digest and URI
references instead of the bytes; compatible if the bytes are kept outside
KSA.)

**Importing the C2PA trust list: conditional yes.** R-I-02 says import SHALL
NOT *require* the foreign object to become a native trust anchor; it does not
forbid choosing it. The stronger rule is in SPEC-0004 §4.3 and §4.4.
Conditions:
- opt-in per context;
- pinned by digest and never auto-followed (SPEC-0004 §11.1);
- accepted by a person (§4.4, W-15);
- a short `not-on-or-after`;
- X.509 chain checks at ingest in a sandbox, so the evaluator stays offline
  (§3).

Each attestation carries `c2pa-trust-list=<digest>`, and the owner's trust
range pins the allowed digests. Record the validation time separately. USF
measured 30 certificates from 17 organisations on 2026-10-10 (sha256
75cacc98...64aea5, research/0004 §4.3); this paper counted 34 from 21 on
2026-12-14, which is why pinning matters.

**Export.** Embedded C2PA (WAV RIFF `C2PA` chunk, ID3v2 GEOB for MP3 and
FLAC, BMFF `uuid` box for M4A); USF marks the embedding details
"unverified", but section 6.1 checks them against 2.5 Appendix A. c2pa-rs
supports flac, m4a, mp3, wav and `.c2pa` sidecars, not Ogg, Opus or AIFF,
and trusts the file extension over the content, which is an ingest risk
(section 4 checks type by content first). Use a `.c2pa` sidecar for
bit-perfect masters. A detached KSA attestation on the final-file SHA-256
travels as a sidecar, not embedded. Keep separate C2PA certificate and KSA
export keys (SPEC-0002 §13.2, W-02, W-03); the owner delegates through
`trust`, with no `may-delegate` and short validity. Delegation revocation is
not enforced (PLAN-0002 §4.1.2), so short validity is the real limit. No
personal data in manifests.

**Other corrections.**
- Only ADR-0003, ADR-0004 and ADR-0005 are accepted; SPEC-0001 to SPEC-0005
  are drafts.
- ARCH-0001 §2.3.3 marks AI media provenance as not scoped; PLAN-0002 §4.3
  puts X.509 import out of scope; R-I-01 has no C2PA row.
- The time floor must not use `issued`; use an external timestamp (SPEC-0001
  §11; C2PA TSA tokens as an option), with `at` as an explicit input.
- `audio-essence` needs a SPEC-0003 definition and falls under the ADR-0002
  reopening.
- Console roles map to SPEC-0004 §4.4 and W-15; a device persona cannot
  accept anchors by default.

## 7. Rights and licensing

Rights are recorded, not inferred. Keep the existing rule: `dc.rights` holds
an SPDX id, `LicenseRef-proprietary` or `LicenseRef-unknown`, never guessed.
A C2PA manifest may carry rights or licensing assertions, and a KSA statement
may carry a licence claim; both are recorded as claims by their signer and
shown next to, not instead of, the recorded licence. Venue playback of NC or
unknown-licence items keeps the existing warning.

## 8. Recommendations and staged plan

### 8.1 What to check at ingest

1. Source and root recorded (drive, share, pack, user upload), with the root's
   `trust` level.
2. Size within limit; not a symlink; path inside the root.
3. Type detected from content; matches extension; on the allow-list.
4. Structural validation and metadata and art limits.
5. Sandboxed probe, tag read, art decode and full test decode, with time and
   memory limits.
6. SHA-256 computed.
7. Provenance: look for an embedded or sidecar C2PA manifest and any KSA
   statement or publisher signature for this hash; validate in the sandbox;
   record the signer's SPKI digest as an external identity; do not map or
   accept signers automatically. If a C2PA manifest is present, the ingest key
   records the verification result as its own attestation (sections 6.7 and
   6.8). No manifest means "not evaluated", the neutral unknown. A person
   accepts signers later (SPEC-0004 §4.4).
8. Optional fingerprint (Chromaprint) for identification and duplicate hints,
   and, for lossless files, the optional `audio-essence` digest [proposed].
   Both are computed in the sandbox.
9. Licence recorded from the source or manifest, never guessed.
10. Optional transcode to a canonical copy for untrusted sources. The
    transcoding key attests `derived-from` and `transform` about the new
    digest, and both essence digests for lossless conversions (KSA review).

### 8.2 Staged plan

| Stage | Goal | Work |
| --- | --- | --- |
| 0 | Record | Per-file trust record (section 9) in the index; SHA-256 for every indexed file; console shows "unchecked" honestly |
| 1 | Safety | Quarantine, content-type allow-list, structural checks and limits, sandboxed inspector as a Rust routine; regression corpus of malformed files; confine MPD |
| 2 | Integrity | Signed library manifests; verify on read and schedule; drift returns a file to quarantine |
| 3 | Our own provenance | Unit capture and render attestations as KSA statements; C2PA signing on export for WAV, FLAC, MP3, M4A |
| 4 | Imported provenance | Read C2PA on ingest (sandboxed), record signers as external identities, owner accepts signers by a separate attestation, console provenance view |
| 5 | Hardening | Transcode-on-ingest policy per root, fingerprints, optional soft-binding lookup only where a repository is trusted |

Each stage is a repeatable Rust routine with tests, deployed like any other
change.

## 9. What to record per file

| Field | Meaning |
| --- | --- |
| `sha256`, `bytes`, `mtime` | Integrity at ingest |
| `source_root`, `source_trust`, `ingested_at`, `ingested_by` | Where it came from and who added it (a console user or group, once those exist) |
| `detected_type`, `declared_ext`, `type_match` | Safety: content type |
| `safety_state` | `quarantined`, `passed`, `failed`, `timeout`, `skipped-legacy` |
| `safety_checks` | Which checks ran, inspector version, limits applied, failure reason |
| `canonical_sha256`, `derived_from` | If transcoded on ingest |
| `integrity_state`, `last_verified_at` | `ok`, `changed`, `missing` |
| `c2pa_state` | `none` (not evaluated), `valid-unmapped` (verified; signer not yet accepted by the owner), `valid-accepted` (signer accepted by an owner attestation), `invalid` (with an enum reason such as `invalid-signature`, `hard-binding-mismatch`, `chain-untrusted`), `unsupported-format` |
| `c2pa_signer`, `c2pa_manifest_sha256`, `c2pa_actions` | Imported evidence |
| `ksa_statements` | Statement digests (SHA-256 of the signed TBS bytes) of detached KSA statements about this file digest, with speaker, expiry (`valid.not-on-or-after`) and the `trust` range under which each was evaluated |
| `c2pa_ingest_attestation` | Statement digest of the ingest key's attestation recording the C2PA verification result: manifest digest, signer SPKI digest, trust-list digest, verified-at, result. Record shape is decision D2 [proposed] |
| `c2pa_unmapped` | Unmapped assertions: manifest digest, raw manifest bytes kept outside KSA, unmapped list or `c2pa-assertion-ref` entries [proposed] |
| `audio_essence` | Optional record: pcm-form, rate, channels, bits, layout, digest of the decoded PCM; lossless files only [proposed] |
| `fingerprint` | Chromaprint, optional |
| `musicbrainz_ids` | From tags, marked as unsigned |
| `rights` | As today |

## 10. What the console shows

Show the four kinds of trust as separate indicators, never one combined
"trusted" badge:

- **Safety:** Checked / Quarantined / Failed (with reason) / Not yet checked.
- **Integrity:** Unchanged since ingest / Changed (re-check) / Missing.
- **Provenance:** Created on this unit (attested) / Signed by *accepted
  signer* / Signed by *signer not yet accepted* / No provenance (unknown).
  "No provenance" is neutral (verdict "not evaluated"). Provenance badges show
  who said something, from an evaluation against the owner's anchors, not
  that it is true (SPEC-0004 §10.4).
- **Rights:** the licence badge as today.

A file details view lists the checks, the hashes, the signer (by SPKI digest
and any owner name binding) and its acceptance, and the statements with their
speaker, the `trust` range used and their expiry. Filters: quarantined,
changed, attested, accepted provenance. Actions: re-inspect, release from
quarantine (for a role allowed to do so), verify.

## 11. Questions for KSA, Weft and USF Provenance, and decisions for the owner

### 11.1 Status of the original questions

Rows are labelled by topic, not by number, to avoid clashing with the
numbering in 11.2.

| Topic | Answer so far | Status |
| --- | --- | --- |
| Signer mapping | No publishing of the signer's key: a key can publish only its own key. The signer is an external identity, identified by the SHA-256 of its SubjectPublicKeyInfo, and the certificate is a foreign identity claim. The ingest key attests the verification result; accepting a signer is a separate owner decision made by a person | Mechanism agreed by KSA and USF Provenance. The record shape conflicts (D2) |
| C2PA trust list as anchor | Never required. USF Provenance: conditional yes, opt-in per context, pinned by digest, accepted by a person, short validity, chain checks sandboxed at ingest | Conditional proposal; owner decision (D4) |
| Statement types and targets | **[core]** (draft specs) Detached `attestation` statements target the file digest or a description. **[proposed]** `audio-essence` record. Weft: exports cover asset hash and manifest hash; captures hash after embedding | Vocabulary proposed (D5) |
| Keys | Weft: owner delegates a scoped, short-lived capture role; validity limits damage; storage preference secure-element HAT, encrypted keystore, plaintext only briefly. KSA and USF Provenance: separate keys for capture, ingest, library manifest and C2PA export, short leases | Proposed (D6) |
| Unmapped C2PA assertions | Do not translate. KSA: `c2pa-assertion-ref` record (manifest digest, JUMBF URI, hashed-uri digest), manifest bytes outside KSA. USF Provenance: manifest digest, raw bytes, unmapped list | Answered as proposals |
| Time | Time floor ratchets only on the Pi's own log or authenticated time, never on `issued`. Weft: NTS via chrony, recorded time source and uncertainty, RTC fallback, hash chain of captures, first-seen time for revocation. USF Provenance: external timestamp, C2PA TSA tokens optional, `at` explicit | Proposed (D7) |
| Fingerprints and watermarks | For recovery, not trust | Answered for trust decisions |

### 11.2 Still open

1. **Signer mapping details.** Decide D2 (record or scalar attributes). Which
   suite, if any, represents P-256 signer keys (suite 2 needs an ADR)? Who
   leads the WP5 X.509 mapping spec, which is not written?
2. **Trust list import.** Decide D4.
3. **Vocabulary.** Decide D5. Expiry is `valid.not-on-or-after` and scope is a
   `trust` range; statements have no audience field.
4. **Keys.** Decide D6. Also: is KSA suite 2 specified for Secure Enclave
   owner keys, and how does one local user authentication per owner approval
   map to the iPhone console app?
5. **Console authority.** Which console roles may add roots, release
   quarantined files, accept a signer, or export signed audio? Roles map to
   SPEC-0004 §4.4 and W-15; a device persona cannot accept anchors by default.
6. **Export profile.** Decide D8. What goes in the C2PA manifest (actions,
   device, no personal data)?
7. **Time.** Decide D7.
8. **Re-encodes.** KSA answered the mechanism (6.7). Decide the policy for
   carrying statements from a source file to a derived file.

### 11.3 Decisions for the owner

| ID | Decision | Options |
| --- | --- | --- |
| D1 | Overall split | "KSA inside, C2PA at the boundary" is where the inputs point; not decided |
| D2 | Shape of the C2PA verification statement | KSA: one `record` attribute `c2pa-verification`. USF Provenance: scalar attributes only, so trust ranges can scope them |
| D3 | Signer identity for non-Ed25519 C2PA keys | SPKI digest as an interim identity for all signers (USF Provenance), or wait for suite codes; P-256 needs an ADR; no new suite codes without the owner's sign-off |
| D4 | Importing the official C2PA trust list | Never, or opt-in per context under USF Provenance's conditions |
| D5 | Media vocabulary | Accept the proposed `define` (`c2pa-verification`, `c2pa-signer`, `audio-essence`, `derived-from`, `transform`, `c2pa-assertion-ref`) and its PCM form; it falls under the ADR-0002 reopening |
| D6 | Unit keys | Key separation, delegation length, storage (secure-element HAT or not), rotation |
| D7 | Time | NTS servers, anchor frequency for the capture hash chain, acceptable uncertainty per source |
| D8 | Export | Embedded C2PA versus `.c2pa` sidecar per format; separate export keys |

## 12. Sources

- C2PA Technical Specification 2.5 (October 2026): https://spec.c2pa.org/specifications/specifications/2.5/specs/C2PA_Specification.html
- C2PA specifications index: https://spec.c2pa.org/specifications/
- C2PA, Applying Content Credentials to Music Assets: https://spec.c2pa.org/specifications/specifications/2.4/music/guidance_applying_content_credential_music_assets.html
- C2PA soft binding algorithm list: https://github.com/c2pa-org/softbinding-algorithm-list
- C2PA trust list: https://github.com/c2pa-org/conformance-public/tree/main/trust-list
- c2pa-rs: https://github.com/contentauth/c2pa-rs
- c2pa-rs supported formats: https://github.com/contentauth/c2pa-rs/blob/main/docs/supported-formats.md
- c2pa-rs support tiers: https://github.com/contentauth/c2pa-rs/blob/main/docs/support-tiers.md
- c2pa-rs usage and Rust version: https://github.com/contentauth/c2pa-rs/blob/main/docs/usage.md
- AcoustID: https://acoustid.org/webservice
- MusicBrainz identifiers: https://musicbrainz.org/doc/MusicBrainz_Identifier
- USF Provenance drafts: https://github.com/m-of-n/mofn
- KSA position on console access control and audio-file trust (Part B), draft for review, received 2026-12-14
- KSA reply on the media catalog (holdings, digest targets): draft, 2026-12-13
- Weft review of PR #27 at cbe07ea: opinion and proposals, received 2026-12-14
- KSA review of PR #27, draft, received 2026-12-14
- USF Provenance review of PR #27, drafts at mofn 2756ca8, received 2026-12-14
