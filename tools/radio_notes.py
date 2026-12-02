# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""Annotations for the Radio catalog: controlled category tags, the format note, and the extra
sentence of description for each hand-curated station. Used by tools/radio-catalog.py."""
import re

# Controlled vocabulary for `cats` (what the Radio page's tag chips filter on), in display order.
CATS = [
    ("jazz", "Jazz"),
    ("classical", "Classical"),
    ("ambient", "Ambient & drone"),
    ("electronic", "Electronic"),
    ("eclectic", "Freeform & eclectic"),
    ("world", "World & regional"),
    ("news", "News & talk"),
    ("community", "Community & college"),
    ("experimental", "Experimental & art"),
    ("sleep", "Noise & sleep"),
    ("rock", "Rock & folk"),
    ("pop", "Pop & hits"),
    ("public", "Public radio"),
]

GROUP_CAT = {"ambient": "ambient", "electronic": "electronic", "eclectic": "eclectic", "lab": "experimental", "jazz": "jazz",
             "classical": "classical", "rock": "rock", "world": "world", "talk": "news", "noise": "sleep", "community": "community", "pop": "pop"}

# tag keyword (substring of a lower-case tag) -> category
TAG_CAT = [
    ("jazz", "jazz"), ("swing", "jazz"), ("bebop", "jazz"), ("bossa", "jazz"), ("big band", "jazz"), ("blues", "jazz"),
    ("classical", "classical"), ("baroque", "classical"), ("opera", "classical"), ("early music", "classical"), ("composition", "classical"), ("orchestra", "classical"),
    ("ambient", "ambient"), ("drone", "ambient"), ("space", "ambient"), ("downtempo", "ambient"), ("chillout", "ambient"), ("meditat", "ambient"), ("new age", "ambient"),
    ("electronic", "electronic"), ("house", "electronic"), ("techno", "electronic"), ("trance", "electronic"), ("dubstep", "electronic"), ("idm", "electronic"), ("club", "electronic"), ("synth", "electronic"), ("lounge", "electronic"), ("beats", "electronic"), ("drum", "electronic"),
    ("freeform", "eclectic"), ("eclectic", "eclectic"), ("variety", "eclectic"), ("indie", "eclectic"), ("alternative", "eclectic"),
    ("world", "world"), ("latin", "world"), ("african", "world"), ("arabic", "world"), ("reggae", "world"), ("celtic", "world"), ("regional", "world"), ("folk", "world"), ("traditional", "world"), ("tropical", "world"), ("exotica", "world"),
    ("news", "news"), ("talk", "news"), ("spoken", "news"), ("public affairs", "news"), ("current affairs", "news"), ("sport", "news"),
    ("college", "community"), ("community", "community"), ("student", "community"), ("campus", "community"),
    ("experimental", "experimental"), ("sound art", "experimental"), ("art radio", "experimental"), ("field record", "experimental"), ("avant", "experimental"), ("noise art", "experimental"), ("transmission", "experimental"), ("new music", "experimental"), ("contemporary", "experimental"),
    ("white noise", "sleep"), ("pink noise", "sleep"), ("brown noise", "sleep"), ("masking", "sleep"), ("sleep", "sleep"), ("rain", "sleep"), ("nature sounds", "sleep"),
    ("rock", "rock"), ("punk", "rock"), ("metal", "rock"), ("singer-songwriter", "rock"), ("oldies", "rock"), ("classic hits", "rock"), ("country", "rock"), ("americana", "rock"),
    ("pop", "pop"), ("top 40", "pop"), ("hits", "pop"), ("hip-hop", "pop"), ("hip hop", "pop"), ("r&b", "pop"), ("soul", "pop"), ("funk", "pop"), ("dance", "pop"),
    ("npr", "public"), ("public radio", "public"), ("public", "public"),
]

# Curated stations moved to a better primary group
GROUP_MOVE = {"thecore": "community", "kalx": "community", "wxyc": "community", "kfjc": "community", "kzsu": "community",
              "wmbr": "community", "whrb": "community", "kpfa": "community", "wfmu": "eclectic"}

# Extra tag(s) for stations whose own tag list does not carry them
EXTRA_CATS = {
    "wfmu": ["community", "experimental"], "kfjc": ["experimental", "eclectic"], "kzsu": ["eclectic"], "wmbr": ["experimental", "jazz"],
    "whrb": ["classical", "jazz"], "wxyc": ["eclectic"], "kpfa": ["news", "world"], "kalw": ["public", "news"], "kqed": ["public"],
    "npr": ["public"], "kcrw-e24": ["public"], "kcrw-live": ["public", "news"], "wwoz": ["community", "world"], "kcsm": ["community"],
    "kjazz": ["public"], "wbgo": ["public"], "kdfc": ["public"], "kusc": ["public"], "wqxr": ["public"], "wqxr-q2": ["experimental", "public"],
    "thecurrent": ["public"], "wxpn": ["public"], "wfuv": ["community"], "dlf": ["public"], "dlf-kultur": ["public"], "dlf-nova": ["public"],
    "bbc-ws": ["public"], "swiss-classic": ["public"], "swiss-jazz": ["public"], "swiss-pop": ["public"], "cz-live": ["public"],
    "fip": ["public", "world", "jazz"], "francemusique": ["public"], "dublab": ["community", "ambient"], "cashmere": ["community"],
    "resonance": ["community"], "aporee": ["ambient"], "noods": ["community"], "dfm": ["community"], "alhara": ["community"],
    "oroko": ["community"], "refuge": ["community"], "foundation": ["community"], "nts1": ["experimental", "jazz"],
    "nts2": ["experimental", "world"], "asp": ["sleep"], "wgxc": ["community"], "wavefarm-ta": ["community"],
    "worldwide": ["jazz", "world"], "ditch": ["community"], "worm": ["community"], "linn-jazz": ["jazz"], "poolsuite": ["pop"],
}

# One sentence of context or listening advice per station, written for this page.
NOTE = {
    "rp-main": "Radio Paradise has no DJ patter and no commercials, so the music runs end to end; the 320 kbit/s AAC stream is the best-sounding lossy choice on this page.",
    "rp-flac": "Expect a steady 1.4 Mbit/s of data; if it stutters on Wi-Fi, use the AAC Main Mix instead.",
    "rp-mellow": "Good for evenings and low-volume listening; the dynamics are gentle.",
    "rp-rock": "Leans on album tracks rather than a hit-list, so familiar bands often appear with unfamiliar songs.",
    "rp-global": "Moves between continents track by track, which makes it a good way to find music in a language you do not speak.",
    "kexp": "Check the playlist on the station's site for DJ comments and artist links; sessions are a good test of how a unit handles live, unprocessed recordings.",
    "nts1": "Shows are tied to a live schedule, so the mood changes by time of day; dig into the archive on the NTS site for past episodes.",
    "nts2": "Where Radio 1 follows one live schedule, this channel runs a separate one, so the two rarely overlap.",
    "nts-slowfocus": "Quiet and steady, with long tracks; useful as background for patching or reading.",
    "nts-3": "Long, improvised pieces with wide dynamics, so keep the volume moderate at first.",
    "nts-23": "No beats: listen for room tone, distance and stereo image, which show up the quality of the output chain.",
    "nts-35": "Often sparse and quiet; the dynamic range is much wider than in pop streams.",
    "nts-4": "Light, warm and mid-tempo; easy to leave running all afternoon.",
    "nts-27": "Slow tempos and soft vocals; a good late-evening channel.",
    "nts-21": "Heavy on bass and echo, which makes it a quick check of a system's low end.",
    "nts-22": "Fast turnover between eras and regional styles, with explicit lyrics common.",
    "wfmu": "Run by listeners and volunteers rather than advertisers; each show has its own host, so what plays changes sharply from hour to hour.",
    "wfmu-drummer": "Mostly records from the 1960s to the 1990s, with more drum breaks than a standard soul channel.",
    "wfmu-sheena": "Leans on 1950s and 60s exotica and curiosities from all over, with the occasional spoken-word interlude.",
    "wfmu-ichiban": "Made up of 45s, so the sound is raw, mono in places and full of character.",
    "dublab": "Shows are hosted by residents and guests; the website lists the live schedule and recent mixes.",
    "cashmere": "A mix of music and talk, with live shows from its Berlin studio.",
    "worldwide": "Hosts range from long-time DJs to newcomers, so a single day can span jazz, Brazilian music and club tracks.",
    "resonance": "Programmes range from experimental music to readings and talks, so a quiet or spoken stretch is normal.",
    "aporee": "Because the content is real places, levels vary a lot between clips; a good place to try the unit at low volume.",
    "kwsx": "Presenters keep to no single genre, so the stream is best treated as a discovery channel.",
    "poolsuite": "Extremely consistent in tone; good party or work background.",
    "n10as": "A good source of new club and experimental music from a scene that is hard to follow elsewhere.",
    "corecore-1": "Volunteer-run and ad-free, with a strong sense of curation.",
    "corecore-2": "Quiet but not sleepy; suits focused work.",
    "corecore-3": "Fast tempos and abrupt changes; expect a loud, club-like sound.",
    "ditch": "A genuinely independent station run by a small team of presenters.",
    "noods": "Mixes live shows with a good measure of local-scene news and guest sets.",
    "thecore": "Student-run broadcasts that follow the academic calendar, so summer and winter breaks bring more automated music.",
    "alhara": "Programmes come from presenters in Palestine and from collaborators in other countries; some shows are not in English.",
    "oroko": "Shows are hosted from West Africa and abroad; good for Afrobeats, highlife, amapiano and more.",
    "musicvox": "Mostly Spanish-language presenters and a wide variety of pop and independent music.",
    "bunka": "Spanish-language programmes with plenty of regional music and cultural features.",
    "ipr": "The Vorbis stream is high quality for its size, but not every player supports it; this unit's player does.",
    "dfm": "Expect abrupt changes between genres and long stretches without announcements.",
    "riafc": "Great for hearing music with no obvious western pop framing, including field-archive and ceremonial recordings.",
    "vintobsc": "The bit rate is low (64 kbit/s), so keep expectations for fidelity modest; the music is the draw.",
    "montez": "This listing is the music channel; the press also publishes talk on its site.",
    "wgxc": "Community-run FM station with local news and a lot of experimental programming; the schedule runs by volunteer hosts.",
    "wavefarm-ta": "Features commissioned works for radio, so listeners may hear things that are not music at all.",
    "foundation": "Well known for its London community, with a roster that changes frequently.",
    "soho-music": "Live shows and recorded sets from a central London studio.",
    "twentyft": "Run from Kyiv; the stream carries sets and live shows from the local scene.",
    "ida": "Shows come from studios in Tallinn and Helsinki, with a mix of club music and experimental sets.",
    "worm": "The station is part of an arts venue, so live concert recordings and talks sit beside regular shows.",
    "refuge": "Lots of rotating hosts, so the sound changes hour by hour.",
    "systrum-ssr1": "Few interruptions, mostly long tracks, which suits focused work.",
    "systrum-ssr2": "Higher energy than SSR1, but still mostly instrumental.",
    "kfjc": "Run by volunteers from a college campus, with shows scheduled by genre.",
    "kzsu": "Volunteer DJs and student hosts run specialty shows through the week.",
    "kalx": "Run by students and volunteers; specialty shows through the week cover genres far beyond indie.",
    "wmbr": "Staffed by MIT students and local volunteers, with specialty shows through the week.",
    "whrb": "Its Orgy broadcasts mean a single composer may dominate a long stretch of the schedule.",
    "wxyc": "Plays vinyl and CDs, and DJs choose their own music.",
    "kpfa": "Part of the Pacifica network, mixing news, interviews and music in a long-running schedule.",
    "kalw": "Weekday daytime is mostly news; evening and weekend programming moves toward music and local voices.",
    "kqed": "A low-bitrate stream (32 kbit/s), so speech is clear but music sounds thin.",
    "npr": "A lower-bitrate talk feed; ideal for news, not for critical listening.",
    "kcrw-e24": "KCRW's website shows what is playing, with links to the artists.",
    "kcrw-live": "News and talk by day and music by evening, so the mood shifts through the schedule.",
    "wwoz": "Around late April and early May the station carries live sets from the New Orleans Jazz & Heritage Festival.",
    "kcsm": "A lower bitrate (96 kbit/s) means the sound is a little compressed, but the programming is strong.",
    "kjazz": "A steady daytime diet of mainstream jazz, with blues programmes in the evening.",
    "wbgo": "Many shows take in live performances from New York-area clubs.",
    "kdfc": "Familiar repertoire with a light, accessible presentation.",
    "kusc": "A good-sounding station for background classical listening.",
    "wqxr": "Carries live concert broadcasts and shows from the New York music community.",
    "wqxr-q2": "Programming ranges from piano miniatures to electronic works, making it a good place to find new composers.",
    "thecurrent": "Daytime sets are mostly current indie and alternative, with local Minnesota artists in rotation.",
    "wxpn": "Known for in-studio sessions and the long-running World Cafe programme.",
    "wfuv": "Plays a lot of singer-songwriters and folk; the stream bit rate is modest (65 kbit/s), so the sound is a bit compressed.",
    "bbc-ws": "A low-bitrate stream (56 kbit/s) that favours speech clarity over music quality.",
    "dlf": "Lots of news and long-form documentary content in German.",
    "dlf-kultur": "Includes concerts and radio plays on the weekend.",
    "dlf-nova": "Short, sharp programmes of science and ideas, with plenty of fresh music in between.",
    "fip": "Without ads and with a short speaker link every few tracks, it is one of the best ways to discover music with no genre fences.",
    "fipjazz": "Where the main FIP stream jumps between genres, this channel stays within jazz traditions from swing to modern.",
    "fipgroove": "Built for dancing and good moods, with soul and funk standards beside newer artists.",
    "fipworld": "Travels from West Africa to Brazil to the Middle East in a single hour.",
    "fipelectro": "Mixes dancefloor tracks with calmer ambient cuts.",
    "fiprock": "Spans classic albums and new bands with little talk.",
    "fipreggae": "A relaxed stream centred on roots, dub and rocksteady.",
    "fipnouveautes": "Highlights new releases from across French and international pop.",
    "francemusique": "Presenters speak French; the music is the draw, with live concert relays through the evening.",
    "fm-contemporaine": "Good for discovering new composers; expect abrupt dynamics.",
    "fm-jazz": "A calm 24-hour jazz stream with little interruption.",
    "fm-classiqueplus": "Much like Radio France's main classical station, with fewer talk breaks.",
    "fm-concerts": "Sound quality is high, since the sources are broadcast-quality live recordings.",
    "swiss-classic": "Announcements are rare and brief, which makes it handy for all-day background listening.",
    "swiss-jazz": "A tidy, calm selection that avoids avant-garde extremes.",
    "swiss-pop": "Smooth and unobtrusive, with very few announcements.",
    "linn-jazz": "Because it is 320 kbit/s MP3, it sounds noticeably cleaner than most jazz streams.",
    "linn-classical": "Fine for listening tests, since the source material is typically well recorded.",
    "cz-live": "Run by a Dutch non-profit and mostly just music with minimal Dutch announcements.",
    "cz-baroque": "Mostly harpsichord, strings and choral works from the 1600s and 1700s.",
    "cz-early": "Rarely heard repertoire for lutes, viols and voices.",
    "cz-jazz": "From swing to modern, with relatively little talk.",
    "asp": "Keep the volume low; the streams are designed to be left running overnight.",
    "hirsch-chill": "Calm, loop-friendly sets, suitable for background listening.",
    "hirsch-electro": "Beat-driven but not aggressive; a solid work-day option.",
    "hirsch-psy": "Fast tempos, typically around 140 BPM or more; best at moderate volume.",
    "flux-chillhop": "Laid-back beats with a lot of jazz and soul samples.",
    "noise-brown": "Brown noise rolls off the highs; many people find it the most soothing of the three colours.",
    "noise-pink": "Pink noise has equal energy per octave, so it sounds more balanced than white noise.",
    "noise-white": "White noise has equal energy at every frequency, so it sounds bright and hissy.",
}

SOMA_NOTE = "SomaFM is an independent, listener-supported network run from San Francisco, with no advertising and a hand-picked playlist on every channel."

FMT_BY_ID = {
    "kexp": "Live DJs around the clock, with in-studio sessions", "nts1": "Live shows on a daily schedule, with archive repeats",
    "nts2": "Live shows on a daily schedule, with archive repeats", "wfmu": "Live volunteer DJ shows, freeform (no playlists)",
    "resonance": "Scheduled art-radio programmes (music, readings, sound works)", "aporee": "Continuous shuffle of recordings from a sound map",
    "bbc-ws": "News and talk, programmed hourly", "dlf": "News and talk, programmed hourly", "npr": "News and talk programme feed",
    "kqed": "News and talk with pledge drives", "kalw": "News and local features, with music in the evening",
    "kcrw-live": "News by day, music shows in the evening", "kcrw-e24": "Non-stop music channel, no talk",
    "fip": "24/7 music mix with short spoken links in French", "asp": "Continuous ambient stream",
}


def fmt_for(st):
    i = st["id"]
    if i in FMT_BY_ID:
        return FMT_BY_ID[i]
    if i.startswith("soma-"):
        return "24/7 curated channel, no ad breaks"
    if i.startswith("rp-"):
        return "24/7 hand-built mix, no DJ talk or ads"
    if i.startswith("nts-"):
        return "Endless mixtape: continuous rotation of archived shows"
    if i.startswith("wfmu-"):
        return "Continuous themed channel from WFMU's DJs"
    if i.startswith("fip"):
        return "Radio France web channel: continuous mix, short French links"
    if i.startswith("fm-") or i == "francemusique":
        return "Radio France music channel, French presenters"
    if i.startswith("noise-"):
        return "Continuous test signal, no programme"
    if i.startswith(("swiss-", "linn-", "cz-")):
        return "Continuous music channel, very little talk"
    if i.startswith("hirsch-") or i == "flux-chillhop":
        return "Continuous automated mix"
    if st.get("fmt"):
        return st["fmt"]
    t = " ".join(st.get("tags", [])).lower()
    if "college" in t or "student" in t:
        return "Live volunteer DJ shows, schedule varies"
    if st.get("ads") == "pledge":
        return "Scheduled programmes, listener pledge drives"
    if "dj shows" in t or "community" in t or "freeform" in t:
        return "Live DJ shows and mixes, schedule varies"
    return "Continuous stream"


def cats_for(st):
    out = []

    def add(c):
        if c and c not in out:
            out.append(c)

    add(GROUP_CAT.get(st["group"]))
    for t in st.get("tags", []):
        t = t.lower()
        for k, c in TAG_CAT:
            if k in t:
                add(c)
    for c in EXTRA_CATS.get(st["id"], []):
        add(c)
    if st.get("lang") and st["lang"] != "en":
        add("world")
    order = [c for c, _ in CATS]
    return sorted(out, key=lambda c: order.index(c))[:5]


def describe(st):
    """Final description: the curated sentence(s), plus a note for stations that have one."""
    d = st["desc"].strip()
    extra = NOTE.get(st["id"])
    if st["id"].startswith("soma-") and not extra:
        extra = SOMA_NOTE
    if extra and extra not in d:
        d = d.rstrip() + " " + extra
    return d
