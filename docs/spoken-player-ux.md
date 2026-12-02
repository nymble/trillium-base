<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Spoken player: usability research and design

The Spoken console app plays audiobooks, lecture courses, oral history, radio, audio drama,
comedy albums, podcasts and language courses from the shared library. This note records what
the best listening apps do, what we took, and how the layout adapts from a monitor to a phone.

## What the best apps do

| App | Worth copying | Pitfalls they show |
|---|---|---|
| Apple Books (audiobooks) | Big cover and one Play/Resume button; speed 0.5–2× in 0.25 steps; moon icon with 5/15/30/60/90 min and *end of chapter*; chapter list one swipe away; a *Continue* shelf first | Speed tops out at 2×; little metadata beyond title and author |
| BookPlayer (open source, iOS) | Chapters with a chapter-vs-book progress toggle; speed 0.5–4×; smart rewind after a pause; sleep by time or end of chapter; bookmarks with notes; mark finished; configurable skip lengths | Library is folders only: no authors, series or narrators |
| Audiobookshelf (self-hosted) | Home shelves: *Continue listening*, *Recently added*, series; pages for authors, narrators, series and collections; progress bars that read finished vs in progress at a glance; collapse a series into one tile | Many settings exposed at once; the web player bar is dense |
| Libby | 15 s skips; a timeline with chapter breaks; bookmarks and highlights; **recent places / undo a jump**; per-book speed | Heavy navigation chrome on phones |
| Prologue (Plex audiobooks) | Browse by author, collection and series; book page tabs *Chapters / Bookmarks / History*; per-book speed; sleep at end of chapter; auto-rewind | None notable for us |
| Audible | Chapter time remaining in the player; a "go back to where you were" after an accidental scrub (users ask for this a lot) | Store-first home; progress hidden behind menus |
| Pocket Casts, Overcast | Variable speed with pitch kept; trim silence (Smart Speed); per-show speed; up-next queue | Podcast-specific (episodes, feeds) |

Sources: Apple Books support pages for audiobook controls and sleep timer; BookPlayer README and
App Store notes; Audiobookshelf docs (library, shelves, series, collections); Libby help
(timeline, bookmarks, "recent places"); Prologue App Store notes; Audible user forums on
accidental scrubbing; Pocket Casts and Overcast feature pages.

## Choices for the alpha

1. **Home is for resuming.** *Continue listening* cards first (cover, progress, time left at the
   current speed), then *Collections*, *Browse* chips (kinds and categories with counts) and
   *Recently added*. (Apple Books, Audiobookshelf.)
2. **Browse the way people remember books:** tabs for Authors, Series, Categories, Narrators,
   Collections and All titles. Series are ordered by their number. (Audiobookshelf, Prologue.)
3. **One button on the book page.** Play / Resume / Play again plus *Mark as finished*; time
   left and chapter *n of m* under a progress bar. Tabs *Chapters / Bookmarks / Details*.
   Chapters are grouped by part or disc with each part's length; listened chapters get a tick and
   the current one the accent. Details shows the item id, where each fact came from, and a
   *For the Librarian* list of what is missing. (Prologue, BookPlayer, Libby.)
4. **Player bar:** back 15 s / play / forward 30 s (both configurable), a **chapter** scrubber
   with elapsed and *remaining at the current speed*, a speed pill, the moon sleep timer, a
   bookmark button, the Spoken volume and the console's output picker. The full player (a side
   panel on a monitor, full screen on a phone) adds previous/next chapter, a chapter vs whole
   book scrubber switch, speed presets 0.75–3× plus a fine slider (0.05 steps), sleep presets
   5–90 min and *end of chapter*, a bookmark note, and the chapter and bookmark lists.
5. **Undo a jump.** Any seek of more than a minute (chapter tap, scrub, bookmark) shows
   *Back to h:mm:ss* for 15 s. (Libby's recent places; the Audible complaint.)
6. **Smart rewind** after a pause: 3 s after 30 s, 10 s after 5 min, 30 s after an hour.
   (BookPlayer, Prologue.)
7. **Speed is per item** and remembered with the resume point; pitch is kept (WSOLA time
   stretch). Any speed other than 1× is labelled as time-stretched and never bit-perfect.
8. **Covers from the archive first.** The player looks for the filed `cover.jpg` in the item folder (Details reports the source
   as Archive), then `folder.jpg` or a `front*.jpg`, then art embedded in an audio file, then a generated cover
   (kind, title and author on a muted theme-palette panel with a “Spoken” mark, so a shelf of
   untagged files still reads well). The Details tab names the image source. Published art is
   staged for the Librarian to file with the item; the player never writes to the NAS.
9. **Honest states:** items the alpha cannot decode (HE-AAC today) say so on the tile and the
   book page and have no play button. Ogg Opus is playable.
10. **Keys** on a monitor: space play/pause, ← → skip, [ ] chapter, Esc closes the full player.

## Responsive plan

| Width | Layout |
|---|---|
| Monitor (≥ 1100 px) | Side nav; 5–8 tiles per row; book page with a 260 px cover beside the text and a two-column chapter list; one-row player bar; full player as a 440 px side panel over the page |
| Tablet / iPad (760–1100 px) | Same pages; 200 px cover; one-column chapters; the player bar wraps to two rows (info and transport, then scrubber and extras) |
| Phone (< 760 px) | Bottom tab bar (the console's); search on its own row; 2–3 tiles per row; book page stacks (cover centred, full-width Play); the bar shrinks to cover, title, back 15 and play with a thin progress line; tapping it opens the full-screen player. Touch targets ≥ 44 px |

The ZPOD has a smaller screen but the same model: Continue listening, a book page, the player
with chapters, speed and sleep. The API (`/spoken/...`) is the contract a ZPOD, iPad or iPhone
client would use; nothing in it is specific to the console page.

## Later

Trim silence, a per-item listening history, chapter-level bookmarks export, CarPlay-style large
controls for the phone, collections editing, and embedded chapters (M4B, ID3 CHAP).
