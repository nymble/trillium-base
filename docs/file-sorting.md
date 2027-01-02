<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Sorting files: where to use code and where to use a model

Status: **draft for the owner's review, 2026-12-19. Design only.** It applies the no-AI rule (NA1 to NA9 in
[home-apps.md](home-apps.md#2-the-no-ai-rule)) to one common job. Model: [local-llm.md](local-llm.md).

## 1. The answer

**Code sorts. A model may suggest an answer for what code could not settle. A person accepts it.**

| Use | When |
| --- | --- |
| **Code** | The answer can be computed: hashes, formats, tags, dates, sizes, durations, known names, fixed rules |
| **A model, as a suggestion** | The answer is in the *meaning* of free text, a wrong answer is cheap, and code has already tried |
| **A person** | Two answers are both reasonable, or the decision is a matter of taste |
| **Never a model** | Deleting, overwriting, merging, deciding two files are the same, access, retention, anything signed |

## 2. The steps, in order

Each step handles what it can prove and passes on the rest. Steps 1 to 5 use no model.

| # | Step | Settles |
| --: | --- | --- |
| 1 | **Safety**: size limits, path checks, damaged or locked files | Refused or set aside, with a reason |
| 2 | **Identity**: hash of the file, hash of the audio without tags | Exact duplicates |
| 3 | **Facts**: type from the content (not the extension), tags, duration, capture date | Most routing |
| 4 | **Rules**: names, patterns, track counts, the owner's saved rules | Most of the rest |
| 5 | **Reference data and similarity**: local catalogue, audio fingerprint | Near matches, as candidates only |
| 6 | **Model** (optional): suggests one answer from a fixed list | Nothing by itself |
| 7 | **Person**: review list, grouped by reason | Everything left |

With no model, step 6 is skipped and step 7 gets the same items without a suggestion. Nothing else changes.

### Covering every edge case

Code cannot always know the right answer. It can guarantee that **every file gets a defined, safe outcome**.
The result type makes that a compile-time property:

```rust
pub enum Outcome {
    Sorted { to: Place, because: RuleId },
    Duplicate { of: FileId, proof: Proof },   // only with a hash match
    SetAside { why: Problem },                // damaged, locked, incomplete, too large
    Review { why: Question, options: Vec<Place> },
}
```

- There is no "unknown" or "other" variant without a reason, and no silent skip.
- Files are moved only after a plan is shown. Every move is logged and can be undone.
- The same input and rules always give the same plan.
- A suggestion is a separate record attached to `Review`. It cannot change an `Outcome`.

Tests: one fixture per variant of `Problem` and `Question`; generated names and tags (empty, very long,
mixed scripts, control characters, `..`); fuzzing of each parser; interrupted and repeated runs; a full or
missing drive. Invariant: files in = files accounted for.

## 3. Use cases and their constraints

| Use case | Main constraint | Code does | Model may suggest | Without a model |
| --- | --- | --- | --- | --- |
| **Music albums** | Never merge editions; originals untouched | Duplicates, quality, numbering, tags, catalogue match | Artist, album and track from a messy folder name | Review list |
| **Own recordings** | Cannot be replaced; private | Time, device, scene, length, level, silence | A name from the notes or speech in it | Date and scene as the name |
| **Spoken word, radio shows** | Series and dates matter | Series, episode, date, running order | Topics and summary from a transcript | Title and description only |
| **Samples and patches** | Must be fast while playing | Length, pitch, loudness, loop, key, similar sounds | Tags from a descriptive name | Browse by measured values |
| **Bills, letters, scans** | Private; a wrong amount does harm | Text reading, known senders, dates, totals that add up | Type and sender for a layout not seen before | Inbox folder by date |
| **Mail attachments** | Hostile content | Type check, sender rules, quarantine | A label only, in an isolated job | Sorted by sender and date |
| **Photos and home video** | Volume; family privacy | Capture date, device, place, bursts, exact duplicates | Nothing in the first version | Same |
| **Mixed downloads** | Anything can be in there | Type, source, archive listing, known patterns | A folder from the owner's list | By type and date |
| **Camera footage** | Evidence; runs all the time | Camera, time, event, retention | **Never** for sorting or deletion | Same |
| **Backups, firmware, signed files, keys** | Must be exact | Signature, hash, version | **Never** | Same |

## 4. Choosing for a new use case

Stop at the first "yes":

1. Does a wrong answer lose data, expose it, or affect safety? **Code and a person only.**
2. Can the answer be computed or looked up? **Code.**
3. Do the leftovers share a pattern? **Write another rule.** It is free to run and testable.
4. Is it needed at once, or on many thousands of files? **Code**, with the rest in review.
5. Is the meaning in free text, with a short list of possible answers? **A model may suggest.**
6. Otherwise: **a person.**

Step 3 matters most. Before adding a model, count the review list by reason. Large groups with one cause
need a rule. A model earns its place only on the small, varied groups that remain.

### Cost in time

Estimated from published Pi 5 speeds (42 tokens read and 9 written per second), not measured:

| Model sees | Tokens in, out | Each | 10,000 files |
| --- | --- | --: | --: |
| File and folder names, tags | 300, 40 | 12 s | 32 hours |
| A page or two of text | 1,500, 100 | 47 s | 5.4 days |

So the model works on folders or groups, not single files, and only on the review list.

## 5. Using suggestions without depending on them

- **The question is narrow.** "Which of these five folders, or none?", never "Sort this".
- **Code checks the suggestion:** the folder exists, the track count matches, the date is possible, the name
  appears in the input. A failed check discards it.
- **No confidence score from the model.** It is not reliable. Show the evidence instead.
- **Accepting is one tap and reversible.** Bulk accept works for a group the owner has sampled.
- **Accepted answers become data.** They are saved as decisions that replay without a model. After several
  alike, the unit offers a rule ("Files from this sender go to Bills"), which the owner approves.
- **The need for the model should fall over time.** Track how many items reach step 6. If that does not
  drop, the rules are not learning.
- **Names are hostile input.** A file can be named like an instruction. The job has no tools and a fixed
  list of answers (LM3, LM4, LM6).

## 6. Accept when

| Test | Pass |
| --- | --- |
| Full sort with the model not installed | Every file accounted for; plan, review and undo all usable |
| Same set sorted with and without the model | Identical outcomes; only the suggestions differ |
| Model stopped halfway through | Sort finishes; remaining items have no suggestion |
| Interrupted move, then run again | No loss, no duplicate, same end state |
| Owner reviews 100 leftovers by hand, then with suggestions | Suggestions save time, measured. If not, remove them |
