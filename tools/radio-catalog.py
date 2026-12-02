#!/usr/bin/env python3
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""Build and verify the Radio page's station catalog.

    tools/radio-catalog.py probe  [--only ID,ID]   ffprobe every candidate URL (codec and bitrate)
    tools/radio-catalog.py logos                   find a square logo for each station
    tools/radio-catalog.py export                  write urls.json for the unit-side check
    tools/radio-catalog.py pi-check urls.json      run ON THE UNIT: does each URL deliver audio there?
    tools/radio-catalog.py write pi-check.json     write rust/crates/tbased/web/data/radio-stations.json

Every station below is a free, public, no-login stream. `write` keeps, for each station, the first
candidate URL (https first) that delivered audio on the unit, takes codec and bitrate from ffprobe
where it could open the URL (else from the stream's content type and the table), and drops stations
with no working URL. Work files live in $RADIO_WORK (default /tmp/radio-catalog). probe and logos
need ffprobe, curl and Pillow and run on a workstation; pi-check needs only Python and curl.
"""
import concurrent.futures as cf
import json
import os
import re
import subprocess
import sys
import urllib.parse
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "rust/crates/tbased/web/data/radio-stations.json")
WORK = os.environ.get("RADIO_WORK", "/tmp/radio-catalog")
UA = "trillium-base-radio-catalog/1"

GROUPS = [
    ("ambient", "Ambient & drone"),
    ("electronic", "Electronic & chill"),
    ("eclectic", "Eclectic & indie"),
    ("lab", "Experimental & sound art"),
    ("jazz", "Jazz & soul"),
    ("classical", "Classical"),
    ("rock", "Rock, folk & oldies"),
    ("world", "World & lounge"),
    ("talk", "News & talk"),
    ("tools", "Noise & test tones"),
]

ST = []
# Stations whose scraped page image turned out to be another channel's artwork or a host's banner:
# these get the plain fallback tile.
NO_LOGO = {"fip", "francemusique", "noise-brown", "noise-pink", "noise-white"}


def S(id, name, group, tags, place, cc, ads, home, desc, urls, lang="en", br=0, logo=None, source=None):
    """ads: 'none' = no advertising at all; 'pledge' = listener-supported, with pledge drives and
    sponsor credits; None = not stated."""
    ST.append(dict(id=id, name=name, group=group, tags=tags, place=place, cc=cc, lang=lang, ads=ads,
                   home=home, desc=desc, urls=[urls] if isinstance(urls, str) else urls, br=br, logo=logo,
                   source=source))


# ---------------------------------------------------------------- SomaFM (listener-supported, no ads)
SOMA = "https://somafm.com/"
SF = "San Francisco, US"
# id: (group, tags, description)
SOMA_CH = {
    "groovesalad": ("ambient", ["downtempo", "ambient", "chill"], "The flagship: smooth ambient and downtempo that stays out of the way. A safe default for work or listening tests."),
    "groovesalad2": ("ambient", ["downtempo", "ambient", "chill"], "A second helping of Groove Salad from a different pool of tracks, so it rarely repeats the first channel."),
    "gsclassic": ("ambient", ["downtempo", "ambient", "chill"], "Groove Salad as it sounded in the early 2000s: trip-hop, chillout and lounge classics."),
    "dronezone": ("ambient", ["drone", "ambient", "space"], "Slow atmospheric textures with almost no beats. Long evolving sounds make it a good bed for synth patching."),
    "dz2": ("ambient", ["drone", "ambient"], "Drone Zone's looser sibling: still atmospheric and beat-light, but more varied in colour and mood."),
    "deepspaceone": ("ambient", ["space", "ambient", "experimental"], "Deep ambient, space music and experimental electronics. Wide, dark and spacious; good for headphones."),
    "darkzone": ("ambient", ["dark ambient", "ambient"], "The dark end of deep ambient: low drones and slow-moving menace."),
    "spacestation": ("ambient", ["space", "electronica", "downtempo"], "Spaced-out ambient mixed with mid-tempo electronica."),
    "synphaera": ("ambient", ["space", "ambient", "label"], "Modern electronic ambient and space music from one independent label."),
    "missioncontrol": ("ambient", ["space", "ambient", "nasa"], "Ambient and electronic music with live NASA mission-control audio mixed in."),
    "n5md": ("lab", ["ambient", "post-rock", "experimental"], "Ambient, modern composition, post-rock and experimental electronic music from the n5MD label."),
    "sf1033": ("lab", ["ambient", "scanner", "field"], "Ambient music mixed with real San Francisco public-safety radio traffic. Odd and absorbing."),
    "doomed": ("ambient", ["industrial", "dark ambient"], "Dark industrial and ambient. Heavy, slow and atmospheric."),
    "beatblender": ("electronic", ["deep house", "downtempo"], "Late-night blend of deep house and downtempo. Steady groove for evening work."),
    "cliqhop": ("electronic", ["idm", "glitch"], "IDM: blips, glitches and clicks over mostly beat-driven tracks. Good for hearing small details."),
    "dubstep": ("electronic", ["dubstep", "bass", "dub"], "Dubstep, dub and deep bass. Heavy low end; a good low-frequency test for a sub."),
    "fluid": ("electronic", ["instrumental hip-hop", "future soul"], "Instrumental hip-hop, future soul and liquid trap."),
    "lush": ("electronic", ["vocal", "downtempo", "electronic"], "Mellow female vocals, many with an electronic edge."),
    "thetrip": ("electronic", ["progressive house", "trance"], "Progressive house and trance for long steady listening."),
    "vaporwaves": ("electronic", ["vaporwave"], "Vaporwave, all the time: slowed, glossy, nostalgic samples."),
    "u80s": ("electronic", ["80s", "synthpop", "new wave"], "Early 80s UK synthpop and new wave, with a few deep cuts."),
    "poptron": ("electronic", ["electropop", "indie dance"], "Electropop and indie dance rock with plenty of sparkle."),
    "defcon": ("electronic", ["hacking", "electronic"], "Music for hacking: the DEF CON year-round channel. Steady electronic for long builds."),
    "brfm": ("eclectic", ["eclectic", "burning man"], "Black Rock FM from the Nevada playa: a wide mix chosen by the festival community."),
    "covers": ("eclectic", ["covers"], "Only cover versions: songs you know by artists you don't."),
    "digitalis": ("eclectic", ["alternative", "rock"], "Digitally affected analog rock to calm the agitated heart."),
    "indiepop": ("rock", ["indie pop"], "New and classic indie pop favourites."),
    "folkfwd": ("rock", ["folk", "indie folk"], "Indie folk, alt-folk and the odd folk classic."),
    "bootliquor": ("rock", ["americana", "country", "roots"], "Americana and roots music: country, bluegrass and outlaw sounds."),
    "seventies": ("rock", ["70s", "album rock"], "Mellow Seventies album rock. Yacht not required."),
    "metal": ("rock", ["metal"], "A wide metal range, from black and doom to prog, thrash and stoner."),
    "insound": ("rock", ["60s", "70s", "euro pop", "psych"], "Sixties and seventies hipster Euro pop where psychedelic melodies meet groovy beats."),
    "7soul": ("jazz", ["soul", "vintage", "45rpm"], "Vintage soul from original 45 RPM vinyl."),
    "sonicuniverse": ("jazz", ["jazz", "avant-garde", "eclectic"], "Eclectic, avant-garde and spiritual jazz that bends the tradition."),
    "bossa": ("world", ["bossa nova", "samba", "brazil"], "Silky Brazilian bossa nova and samba."),
    "illstreet": ("world", ["lounge", "exotica", "bachelor pad"], "Classic bachelor-pad lounge, playful exotica and vintage music of tomorrow."),
    "secretagent": ("world", ["lounge", "spy", "soundtrack"], "Spy-movie lounge: stylish and mysterious. The soundtrack to a stylish, mysterious, dangerous life."),
    "tikitime": ("world", ["tiki", "exotica", "island"], "Classic tiki music and vintage island rhythms."),
    "reggae": ("world", ["reggae", "ska", "rocksteady"], "Reggae, ska and rocksteady, classic and deep cuts."),
    "suburbsofgoa": ("world", ["desi", "world", "asian"], "Desi-influenced Asian world beats and beyond."),
    "thistle": ("world", ["celtic", "folk"], "Celtic roots and branches: Irish, Scottish and beyond."),
    "sfinsf": ("talk", ["author readings", "sci-fi"], "Author readings and discussions from science fiction, fantasy and horror writing."),
}


def soma():
    try:
        ch = json.load(urllib.request.urlopen(urllib.request.Request("https://somafm.com/channels.json", headers={"User-Agent": UA}), timeout=20))["channels"]
    except Exception as e:  # keep going with the table's own URLs
        print("somafm channels.json:", e, file=sys.stderr)
        ch = []
    by = {c["id"]: c for c in ch}
    for cid, (grp, tags, desc) in SOMA_CH.items():
        c = by.get(cid)
        if ch and not c:
            print("somafm: channel gone:", cid, file=sys.stderr)
            continue
        title = c["title"] if c else cid
        urls = [f"https://ice{n}.somafm.com/{cid}-128-mp3" for n in (6, 4, 2, 1, 5)]
        S("soma-" + cid, "SomaFM " + title, grp, tags, SF, "US", "none", SOMA + cid + "/", desc, urls, br=128,
          logo=(c or {}).get("largeimage") or (c or {}).get("image"))


# ---------------------------------------------------------------- the rest
RP = "https://radioparadise.com/"
S("rp-main", "Radio Paradise Main Mix", "eclectic", ["eclectic", "rock", "world"], "Paradise, California, US", "US", "none", RP,
  "Hand-built eclectic mix of rock, world, electronica and singer-songwriters. High-bitrate and never shouty: a very good all-day station.",
  ["https://stream.radioparadise.com/aac-320", "https://stream.radioparadise.com/mp3-320", "https://stream.radioparadise.com/aac-128"], br=320)
S("rp-flac", "Radio Paradise Main Mix (lossless)", "eclectic", ["eclectic", "lossless", "flac"], "Paradise, California, US", "US", "none", RP,
  "The same Main Mix as lossless FLAC: about 1.4 Mbit/s of CD-quality sound. Use it for critical listening on the DAC (needs a solid network link).",
  ["https://stream.radioparadise.com/flac"], br=1411)
S("rp-mellow", "Radio Paradise Mellow Mix", "eclectic", ["mellow", "singer-songwriter", "chill"], "Paradise, California, US", "US", "none", RP,
  "Quieter, slower picks from the same editors: acoustic, downtempo and gentle electronica.",
  ["https://stream.radioparadise.com/mellow-320", "https://stream.radioparadise.com/mellow-128"], br=320)
S("rp-rock", "Radio Paradise Rock Mix", "rock", ["rock", "classic rock", "indie"], "Paradise, California, US", "US", "none", RP,
  "Rock from the sixties to now: classic, alternative and indie, without the repetition of a commercial rock station.",
  ["https://stream.radioparadise.com/rock-320", "https://stream.radioparadise.com/rock-128"], br=320)
S("rp-global", "Radio Paradise Global Mix", "world", ["world", "global", "eclectic"], "Paradise, California, US", "US", "none", RP,
  "World and global beats, from Afrobeat and Latin to Middle Eastern and Asian pop.",
  ["https://stream.radioparadise.com/global-320", "https://stream.radioparadise.com/global-128"], br=320)

S("kexp", "KEXP", "eclectic", ["indie", "eclectic", "live sessions"], "Seattle, US", "US", "none", "https://www.kexp.org/",
  "Seattle's listener-supported station: new indie, deep catalogue, and live in-studio sessions. DJs name every track as it plays.",
  ["https://kexp.streamguys1.com/kexp160.aac", "https://kexp-mp3-128.streamguys1.com/kexp128.mp3", "https://live-mp3-128.kexp.org/kexp128.mp3"], br=160)
NTS = "https://www.nts.live/"
S("nts1", "NTS Radio 1", "eclectic", ["eclectic", "dj shows", "underground"], "London, UK", "GB", "none", NTS + "live/1",
  "Live shows from a worldwide network of DJs and collectors: everything from field recordings and jazz to club music. London-based.",
  ["https://stream-relay-geo.ntslive.net/stream", "http://stream-relay-geo.ntslive.net/stream"], br=256)
S("nts2", "NTS Radio 2", "eclectic", ["eclectic", "dj shows", "underground"], "London, UK", "GB", "none", NTS + "live/2",
  "NTS's second live channel: a separate schedule of shows, often a little more left-field than Radio 1.",
  ["https://stream-relay-geo.ntslive.net/stream2", "http://stream-relay-geo.ntslive.net/stream2"], br=256)
for n, (mid, name, grp, tags, desc) in {
    "mixtape": ("", "Slow Focus", "ambient", ["ambient", "drone", "focus"], "An endless NTS mixtape of slow ambient, drone and quiet electronics."),
    "mixtape3": ("3", "Expansions", "jazz", ["spiritual jazz", "free jazz"], "An endless NTS mixtape of spiritual jazz, fusion and free playing."),
    "mixtape23": ("23", "Field Recordings", "lab", ["field recordings", "sound art"], "An endless NTS mixtape of field recordings and sound art: found sound, place and texture."),
    "mixtape35": ("35", "Sheet Music", "classical", ["modern classical", "composition"], "An endless NTS mixtape of modern classical and composed music."),
    "mixtape4": ("4", "Poolside", "electronic", ["balearic", "sunny", "chill"], "An endless NTS mixtape of warm, sunny, laid-back grooves."),
    "mixtape27": ("27", "Feelings", "jazz", ["soul", "slow jams"], "An endless NTS mixtape of soulful, slow, emotional music."),
    "mixtape21": ("21", "Island Time", "world", ["tropical", "dub", "island"], "An endless NTS mixtape of tropical, dub and island sounds."),
    "mixtape22": ("22", "Rap House", "electronic", ["hip-hop", "rap"], "An endless NTS mixtape of rap, old and new."),
}.items():
    S("nts-" + (mid or "slowfocus"), "NTS " + name, grp, tags, "London, UK", "GB", "none", NTS + "infinite-mixtapes", desc,
      [f"https://stream-mixtape-geo.ntslive.net/{n}", f"http://stream-mixtape-geo.ntslive.net/{n}"], br=256)

S("wfmu", "WFMU", "lab", ["freeform", "eclectic", "college"], "Jersey City, US", "US", "none", "https://wfmu.org/",
  "The longest-running freeform station in the US: no playlists, no ads, and the DJs play whatever they love. Outsider, avant-garde, vintage and strange.",
  ["https://stream0.wfmu.org/freeform-128k.mp3", "http://stream0.wfmu.org/freeform-128k.mp3"], br=128)
S("wfmu-drummer", "WFMU Give the Drummer Some", "electronic", ["hip-hop", "soul", "funk"], "Jersey City, US", "US", "none", "https://wfmu.org/",
  "WFMU's hip-hop, funk and soul channel.", ["http://stream0.wfmu.org/drummer", "https://stream0.wfmu.org/drummer"], br=128)
S("wfmu-sheena", "WFMU Sheena's Jungle Room", "world", ["exotica", "world", "vintage"], "Jersey City, US", "US", "none", "https://wfmu.org/",
  "WFMU's channel for exotica, global oddities and vintage island music.", ["http://stream0.wfmu.org/sheena", "https://stream0.wfmu.org/sheena"], br=128)
S("wfmu-ichiban", "WFMU Rock'N'Soul Ichiban", "rock", ["rock'n'roll", "soul", "rhythm and blues"], "Jersey City, US", "US", "none", "https://wfmu.org/",
  "WFMU's channel for early rock'n'roll, rhythm and blues, garage and soul 45s.", ["http://stream0.wfmu.org/ichiban", "https://stream0.wfmu.org/ichiban"], br=128)
S("dublab", "dublab", "lab", ["experimental", "electronic", "community"], "Los Angeles, US", "US", "none", "https://www.dublab.com/",
  "Listener-supported, non-profit Los Angeles web radio for experimental music, beat culture and new ambient.",
  ["https://dublab.out.airtime.pro/dublab_a", "http://dublab.out.airtime.pro:8000/dublab_a"], br=192)
S("cashmere", "Cashmere Radio", "lab", ["experimental", "ambient", "electronic"], "Berlin, DE", "DE", "none", "https://cashmereradio.com/",
  "Non-profit Berlin station: experimental, electronic and ambient shows, plus talk.",
  ["https://cashmereradio.out.airtime.pro/cashmereradio_b", "http://cashmereradio.out.airtime.pro:8000/cashmereradio_b"], br=192)
S("worldwide", "Worldwide FM", "world", ["global", "jazz", "club"], "London, UK", "GB", "none", "https://www.worldwidefm.net/",
  "A London station founded by a well-known radio DJ: jazz, global grooves, soul and club music from a loose network of resident DJs.",
  ["https://worldwide-fm.radiocult.fm/stream"], br=320)
S("resonance", "Resonance FM", "lab", ["art radio", "experimental", "sound art"], "London, UK", "GB", "none", "https://resonancefm.com/",
  "London's radio art station: experimental music, sound art, readings and one-off programmes. Unusual, sometimes quiet, often surprising.",
  ["https://stream.resonance.fm/resonance", "http://stream.resonance.fm:8000/resonance"], br=192)
S("aporee", "radio aporee", "lab", ["field recordings", "sound maps"], "Berlin, DE", "DE", "none", "https://aporee.org/",
  "Field recordings from the aporee sound map: places, weather, streets and rooms as recorded by listeners around the world. Good for listening tests.",
  ["https://radio.aporee.org:8000/aporee", "http://radio.aporee.org:8000/aporee"], br=192)

# ---------------------------------------------------------------- Instead of Doomscrolling (mapuc.substack.com)
# NTS, dublab, Cashmere and radio aporee are already in the table above and are not repeated.
# source tag is written into the catalog so the Radio page can show where a tip came from.
MAPUC = "via Instead of Doomscrolling"
S("kwsx", "KWSX", "eclectic", ["freeform", "eclectic", "collector"], "London, UK", "GB", "none", "https://radio.kwsx.online/",
  "Independent London internet station with a wide, collector-minded mix that jumps genres without a tight format.",
  ["https://stream.kwsx.online/listen/kwsx/radio.mp3", "https://radioadmin.kwsx.online/listen/kwsx/radio.mp3"], br=320, source=MAPUC)
S("poolsuite", "Poolsuite FM", "electronic", ["80s", "boogie", "funk", "pop"], "Miami, US", "US", "none", "https://poolsuite.net/",
  "A Miami web station of polished 80s and 90s boogie, funk and sun-soaked pop, styled like resort radio.",
  ["https://s5.radio.co/sc9cb59935/listen"], br=192, source=MAPUC)
S("n10as", "N10.AS", "lab", ["freeform", "electronic", "experimental"], "Montreal, CA", "CA", "none", "https://n10.as/",
  "Montreal freeform station for left-of-centre electronic, club and experimental shows.",
  ["https://n10as.radiocult.fm/stream"], br=320, source=MAPUC)
S("corecore-1", "CoreCore 1", "ambient", ["ambient", "electronic", "community"], "Amsterdam, NL", "NL", "none", "https://corecore.cc/",
  "Amsterdam community stream of gentle, ambient and ethereal electronic music, chosen from shared listening.",
  ["https://corecore.void.beauty/stream/1radio"], br=128, source=MAPUC)
S("corecore-2", "CoreCore 2", "electronic", ["electronic", "listening", "community"], "Amsterdam, NL", "NL", "none", "https://corecore.cc/",
  "The mid CoreCore channel: attentive, open listening — still electronic, less background, more focus.",
  ["https://corecore.void.beauty/stream/2radio"], br=128, source=MAPUC)
S("corecore-3", "CoreCore 3", "electronic", ["club", "electronic", "community"], "Amsterdam, NL", "NL", "none", "https://corecore.cc/",
  "The high-energy CoreCore channel: clubby, erratic electronic music built for peak-time listening.",
  ["https://corecore.void.beauty/stream/3radio"], br=128, source=MAPUC)
S("ditch", "DITCH", "lab", ["freeform", "experimental", "eclectic"], "Leyton, London, UK", "GB", "none", "https://ditch.channel/",
  "Leyton freeform station with a taste for the odd, the raw and the overlooked.",
  ["https://s5.radio.co/sd72a8fdcd/listen"], br=192, source=MAPUC)
S("noods", "Noods Radio", "electronic", ["club", "electronic", "community"], "Bristol, UK", "GB", "none", "https://noodsradio.com/",
  "Bristol community radio for club music, leftfield pop and live shows from a tight local scene.",
  ["https://noods-radio.radiocult.fm/stream"], br=192, source=MAPUC)
S("thecore", "90.3 The Core", "eclectic", ["college", "freeform", "variety"], "Piscataway, US", "US", "pledge", "https://thecore.fm/",
  "Student and community FM from Piscataway, New Jersey: college-radio variety live from the Rutgers area.",
  ["https://stream2.thecore.fm:8443/listen/rlc/128", "https://stream2.thecore.fm:8443/listen/rlc/radio.mp3"], br=128, source=MAPUC)
S("lot", "The Lot Radio", "electronic", ["dj sets", "house", "electronic"], "Brooklyn, US", "US", "none", "https://www.thelotradio.com/",
  "Independent Brooklyn station broadcasting from a shipping container on an empty lot, with long live DJ sets.",
  ["https://live-test.thelotradio.com/live/index.m3u8", "https://nyc-prod-catalyst-0.lp-playback.studio/hls/video+85c28sa2o8wppm58/index.m3u8?video=false"], br=0, source=MAPUC)
S("alhara", "Radio Alhara", "world", ["community", "arabic", "global"], "Bethlehem, PS", "PS", "none", "https://radioalhara.net/",
  "Community web radio from Bethlehem, carrying music and voices from Palestine and a wider regional scene.",
  ["https://stream.radioalhara.net/ra"], br=128, source=MAPUC)
S("oroko", "Oroko Radio", "world", ["african", "community", "dj shows"], "Accra, GH", "GH", "none", "https://oroko.live/",
  "Accra-based platform for African and diasporic music, with live shows and a round-the-clock stream.",
  ["https://oroko-radio.radiocult.fm/stream"], br=192, source=MAPUC)
S("musicvox", "MusicVox FM", "world", ["latin", "eclectic", "independent"], "Bogotá–Pasto, CO", "CO", "none", "https://www.musicvoxfm.com/",
  "Independent Colombian station, split between Bogotá and Pasto, with a broad mix of Latin and international sounds.",
  ["https://radio.juanjuiserver.com/radio/8090/radio.mp3", "https://radio.juanjuiserver.com:8090/radio.mp3"], br=192, source=MAPUC)
S("bunka", "Bunka Radio", "world", ["latin", "culture", "community"], "Bogotá, CO", "CO", "none", "https://www.bunkaradio.com/",
  "Bogotá multicultural web radio mixing Latin alternative, folk and global culture.",
  ["https://play14.tikast.com:22021/stream/1/", "http://play14.tikast.com:9009/stream/1/"], br=128, lang="es", source=MAPUC)
S("ipr", "Internet Public Radio", "electronic", ["club", "bass", "experimental"], "Guadalajara, MX", "MX", "none", "https://www.internetpublicradio.live/",
  "Guadalajara platform for club, bass and experimental DJ shows from Mexico and far beyond the city.",
  ["https://stream-relay-geo.internetpublicradio.live/stream/main"], br=256, source=MAPUC)
S("dfm", "DFM RTV INT", "lab", ["freeform", "experimental", "art radio"], "Amsterdam, NL", "NL", "none", "https://dfm.nu/",
  "Long-running Amsterdam freeform art radio: experimental, underground and unformatted, around the clock.",
  ["http://giss.tv:8001/dfm_1.mp3", "http://stereo.dfm.nu/"], br=128, source=MAPUC)
S("riafc", "Radio Is A Foreign Country", "world", ["traditional", "archival", "global"], "United States", "US", "none", "https://www.radioisaforeigncountry.org/",
  "A crate-digger's station of traditional, regional and archival music from outside the usual pop map.",
  ["https://s5.radio.co/s20251311a/listen"], br=192, source=MAPUC)
S("vintobsc", "Vintage Obscura", "eclectic", ["vintage", "obscure", "collector"], "New York, US", "US", "none", "https://vintageobscura.net/",
  "New York web radio devoted to forgotten and overlooked recordings, mostly vintage and off the beaten path.",
  ["https://radio.vintageobscura.net/stream"], br=64, source=MAPUC)
S("montez", "Montez Press Radio", "lab", ["art radio", "experimental", "talk"], "New York, US", "US", "none", "https://radio.montezpress.com/",
  "New York art radio — music, talk and performance from a contemporary art press and its community. This listing uses the music channel.",
  ["https://stream.montezpress.com/icecast/music"], br=128, source=MAPUC)
S("wgxc", "WGXC 90.7", "lab", ["community", "experimental", "sound art"], "Acra, US", "US", "pledge", "https://wavefarm.org/radio/wgxc/about",
  "Wave Farm's community FM in New York's Hudson Valley: experimental sound, local voices and transmission arts.",
  ["https://audio.wavefarm.org/wgxc.mp3", "http://audio.wavefarm.org:8000/wgxc.mp3"], br=128, source=MAPUC)
S("wavefarm-ta", "Wave Farm Transmission Arts", "lab", ["transmission art", "experimental", "sound art"], "Acra, US", "US", "none", "https://wavefarm.org/listen",
  "Wave Farm's dedicated stream for transmission art and experimental radio works.",
  ["https://audio.wavefarm.org/transmissionarts.mp3"], br=128, source=MAPUC)
S("foundation", "Foundation FM", "electronic", ["electronic", "club", "community"], "London, UK", "GB", "none", "https://foundation.fm/",
  "London electronic and club station, known for platforming underrepresented voices on air.",
  ["https://streamer.radio.co/s0628bdd53/listen"], br=192, source=MAPUC)
S("soho-music", "Soho Radio Music", "eclectic", ["eclectic", "live", "club"], "London, UK", "GB", "none", "https://sohoradio.com/",
  "London independent radio from Soho: live music shows across a wide, city-night range.",
  ["https://sohoradiomusic.doughunt.co.uk:8010/320mp3", "https://sohoradiomusic.doughunt.co.uk:8010/128mp3", "http://sohoradiomusic.doughunt.co.uk:8000/320mp3"], br=320, source=MAPUC)
S("soho-culture", "Soho Radio Culture", "talk", ["arts", "talk", "culture"], "London, UK", "GB", "none", "https://sohoradio.com/",
  "Soho Radio's culture channel: talk, arts and the conversation side of the same London station.",
  ["https://sohoradioculture.doughunt.co.uk:8010/320mp3", "https://sohoradioculture.doughunt.co.uk:8010/128mp3"], br=320, source=MAPUC)
S("twentyft", "20ft Radio", "electronic", ["electronic", "dj shows", "community"], "Kyiv, UA", "UA", "none", "https://20ftradio.net/",
  "Independent Kyiv station for leftfield electronic music and live DJ culture.",
  ["https://20ft-radio.radiocult.fm/stream"], br=320, source=MAPUC)
S("ida", "IDA Radio", "electronic", ["electronic", "club", "experimental"], "Tallinn, EE", "EE", "none", "https://www.idaidaida.net/",
  "Tallinn (and Helsinki) platform for electronic, club and experimental shows from the Baltic scene.",
  ["https://broadcast.idaidaida.net:8000/stream"], br=320, source=MAPUC)
S("worm", "Radio WORM", "lab", ["experimental", "art radio", "sound art"], "Rotterdam, NL", "NL", "none", "https://radio.worm.org/",
  "Rotterdam art-space radio from WORM: experimental music, sound art and local culture.",
  ["https://play.streamnerd.nl/worm/worm/icecast.audio", "https://origin.streamnerd.nl/worm/worm/icecast.audio"], br=320, source=MAPUC)
S("refuge", "Refuge Worldwide", "eclectic", ["community", "club", "eclectic"], "Berlin, DE", "DE", "none", "https://refugeworldwide.com/",
  "Berlin community radio with a global roster of DJs and a strong community streak.",
  ["https://streaming.radio.co/s3699c5e49/listen"], br=192, source=MAPUC)
S("systrum-ssr1", "Systrum Sistum SSR1", "ambient", ["ambient", "electronic", "atmospheric"], "Australia", "AU", "none", "https://systrum.net/",
  "Australian independent stream of ambient and atmospheric electronic music.",
  ["https://systrum.net:8443/SSR1"], br=256, source=MAPUC)
S("systrum-ssr2", "Systrum Sistum SSR2", "electronic", ["electronic", "experimental"], "Australia", "AU", "none", "https://systrum.net/",
  "The more beat-driven Systrum channel: electronic and experimental textures.",
  ["https://systrum.net:8443/SSR2"], br=256, source=MAPUC)

S("kfjc", "KFJC 89.7", "lab", ["freeform", "experimental", "college"], "Los Altos Hills, US", "US", "pledge", "https://kfjc.org/",
  "Foothill College's freeform station in the Bay Area: noise, experimental, vintage, punk and everything in between.",
  ["https://netcast.kfjc.org/kfjc-128k-mp3", "http://netcast.kfjc.org/kfjc-128k-mp3"], br=128)
S("kzsu", "KZSU Stanford", "lab", ["college", "eclectic", "freeform"], "Stanford, US", "US", "pledge", "https://kzsu.stanford.edu/",
  "Stanford's student radio: freeform, new music, jazz, local bands and talk.",
  ["https://kzsu-streams.stanford.edu/kzsu-1-128.mp3", "http://kzsu-streams.stanford.edu/kzsu-1-256.mp3"], br=128)
S("kalx", "KALX Berkeley", "eclectic", ["college", "indie", "eclectic"], "Berkeley, US", "US", "pledge", "https://kalx.berkeley.edu/",
  "UC Berkeley's student station: indie, hip-hop, world and specialist shows.",
  ["https://stream.kalx.berkeley.edu:8443/kalx-128.mp3"], br=128)
S("wmbr", "WMBR 88.1", "lab", ["college", "experimental", "freeform"], "Cambridge, US", "US", "pledge", "https://wmbr.org/",
  "MIT's station: experimental, jazz, electronic and world music from students and local volunteers.",
  ["https://wmbr.org:8002/hi", "http://wmbr.org:8000/hi"], br=128)
S("whrb", "WHRB 95.3", "classical", ["college", "classical", "jazz"], "Cambridge, US", "US", "pledge", "https://whrb.org/",
  "Harvard's student station. Famous for its long “orgy” marathons of one composer or artist, plus classical, jazz and rock.",
  ["https://stream.whrb.org/whrb-mp3", "http://stream.whrb.org:8000/whrb-mp3"], br=128)
S("wxyc", "WXYC 89.3", "eclectic", ["college", "indie", "eclectic"], "Chapel Hill, US", "US", "pledge", "https://wxyc.org/",
  "University of North Carolina's student station, among the first to stream on the internet. Indie, jazz and hip-hop.",
  ["https://audio-mp3.ibiblio.org/wxyc.mp3", "http://audio-mp3.ibiblio.org:8000/wxyc.mp3"], br=128)
S("kpfa", "KPFA 94.1", "talk", ["community", "news", "music"], "Berkeley, US", "US", "pledge", "https://kpfa.org/",
  "The first listener-sponsored station in the US: independent news and public affairs by day, world, folk and jazz shows in the evening.",
  ["https://streams.kpfa.org:8443/kpfa"], br=120)
S("kalw", "KALW 91.7", "talk", ["public radio", "local", "news"], "San Francisco, US", "US", "pledge", "https://www.kalw.org/",
  "San Francisco's public radio with local news, community stories and a regular music slot.",
  ["https://kalw-live.streamguys1.com/kalw"], br=128)
S("kqed", "KQED 88.5", "talk", ["npr", "news", "bay area"], "San Francisco, US", "US", "pledge", "https://www.kqed.org/radio",
  "The Bay Area's NPR station: national and local news and public-affairs programmes.",
  ["https://streams.kqed.org/kqedradio", "http://streams.kqed.org/"], br=64)
S("npr", "NPR Program Stream", "talk", ["npr", "news", "public radio"], "Washington, US", "US", "pledge", "https://www.npr.org/",
  "NPR's national programme feed: Morning Edition, All Things Considered and more.",
  ["https://npr-ice.streamguys1.com/live.mp3"], br=128)
S("kcrw-e24", "KCRW Eclectic24", "eclectic", ["eclectic", "indie", "world"], "Santa Monica, US", "US", "pledge", "https://www.kcrw.com/music/shows/eclectic24",
  "KCRW's non-stop music channel: discovery-minded indie, electronica, soul and world music from Los Angeles.",
  ["https://streams.kcrw.com/e24_mp3"], br=192)
S("kcrw-live", "KCRW 89.9 Live", "eclectic", ["public radio", "eclectic", "news"], "Santa Monica, US", "US", "pledge", "https://www.kcrw.com/",
  "KCRW's main broadcast: Morning Becomes Eclectic, Bookworm and other shows, with news in the day.",
  ["https://streams.kcrw.com/kcrw_aac", "https://streams.kcrw.com/kcrw_mp3"], br=256)
S("wwoz", "WWOZ 90.7", "jazz", ["new orleans", "jazz", "blues"], "New Orleans, US", "US", "pledge", "https://www.wwoz.org/",
  "New Orleans jazz, blues, brass bands, gospel and Cajun music from a volunteer-run station. Live local shows during festivals.",
  ["https://wwoz-sc.streamguys1.com/wwoz-hi.mp3", "http://wwoz-sc.streamguys.com/wwoz-hi.mp3"], br=128)
S("kcsm", "KCSM Jazz 91.1", "jazz", ["jazz", "bay area"], "San Mateo, US", "US", "pledge", "https://www.kcsm.org/",
  "Bay Area jazz from College of San Mateo: straight-ahead, Latin and swing, with local presenters.",
  ["https://ice7.securenetsystems.net/KCSM2", "http://ice7.securenetsystems.net/KCSM2"], br=96)
S("kjazz", "KJazz 88.1", "jazz", ["jazz", "los angeles"], "Long Beach, US", "US", "pledge", "https://www.kkjz.org/",
  "Southern California's jazz and blues station.", ["https://streaming.live365.com/a49833"], br=128)
S("jazz24", "Jazz24", "jazz", ["jazz", "pacific northwest"], "Seattle, US", "US", "pledge", "https://www.jazz24.org/",
  "Non-stop jazz from KNKX in Seattle: mainstream and contemporary, in high-bitrate AAC.",
  ["https://knkx-live-a.edge.audiocdn.com/6285_256k", "https://knkx-live-a.edge.audiocdn.com/6285_128k"], br=256)
S("wbgo", "WBGO Jazz 88.3", "jazz", ["jazz", "newark"], "Newark, US", "US", "pledge", "https://www.wbgo.org/",
  "Jazz and blues from Newark, New Jersey, with live concert broadcasts.",
  ["https://ais-sa8.cdnstream1.com/3629_128.mp3"], br=128)
S("kdfc", "KDFC Classical California (Bay Area)", "classical", ["classical", "san francisco"], "San Francisco, US", "US", "pledge", "https://www.classicalcalifornia.org/",
  "Full-time classical music for the Bay Area, from baroque to modern.",
  ["https://18243.live.streamtheworld.com/KDFCFMAAC96_SC", "https://18193.live.streamtheworld.com/CC1_S01AAC_96_SC"], br=96)
S("kusc", "KUSC Classical (Los Angeles)", "classical", ["classical", "los angeles"], "Los Angeles, US", "US", "pledge", "https://www.classicalcalifornia.org/",
  "Classical California's Los Angeles station.", ["https://15053.live.streamtheworld.com/KUSCAAC96_SC"], br=96)
S("wqxr", "WQXR 105.9", "classical", ["classical", "new york"], "New York, US", "US", "pledge", "https://www.wqxr.org/",
  "New York's classical station, with new-music and live-concert programming.",
  ["https://stream.wqxr.org/wqxr", "http://stream.wqxr.org/wqxr"], br=128)
S("wqxr-q2", "WQXR Q2 Music", "lab", ["new music", "contemporary", "classical"], "New York, US", "US", "pledge", "https://www.wqxr.org/q2/",
  "WQXR's channel for new classical, experimental and electro-acoustic composers.",
  ["https://q2stream.wqxr.org/q2", "http://q2stream.wqxr.org/q2"], br=128)
S("thecurrent", "The Current", "eclectic", ["indie", "alternative", "public radio"], "Saint Paul, US", "US", "pledge", "https://www.thecurrent.org/",
  "Minnesota Public Radio's indie and alternative station.", ["https://current.stream.publicradio.org/current.aac", "https://current.stream.publicradio.org/current.mp3"], br=128)
S("wxpn", "WXPN 88.5", "eclectic", ["indie", "singer-songwriter", "public radio"], "Philadelphia, US", "US", "pledge", "https://xpn.org/",
  "University of Pennsylvania's adult-alternative station: indie, roots and singer-songwriters.",
  ["https://wxpnhi.xpn.org/xpnhi"], br=128)
S("wfuv", "WFUV 90.7", "eclectic", ["singer-songwriter", "folk", "rock"], "New York, US", "US", "pledge", "https://wfuv.org/",
  "Fordham University's adult-alternative station: singer-songwriters, folk and Celtic.",
  ["https://onair.wfuv.org/onair-aacplus", "http://wfuv-onair.streamguys.org/onair-hi"], br=64)

S("bbc-ws", "BBC World Service", "talk", ["news", "world", "english"], "London, UK", "GB", "none", "https://www.bbc.co.uk/worldserviceradio",
  "Global news and current affairs in English, around the clock. The BBC's international stream, available outside the UK.",
  ["https://stream.live.vc.bbcmedia.co.uk/bbc_world_service"], br=56)
S("rnz", "RNZ National", "talk", ["news", "new zealand", "public radio"], "Wellington, NZ", "NZ", "none", "https://www.rnz.co.nz/national",
  "New Zealand's public broadcaster: news, current affairs, interviews and music. Ad-free.",
  ["https://radionz-ice.streamguys.com/National_aac128", "https://radionz-ice.streamguys.com/national.mp3"], br=128)
S("dlf", "Deutschlandfunk", "talk", ["news", "german", "public radio"], "Cologne, DE", "DE", "none", "https://www.deutschlandfunk.de/",
  "German public radio news and talk. In German.", ["https://st01.sslstream.dlf.de/dlf/01/128/mp3/stream.mp3"], lang="de", br=128)
S("dlf-kultur", "Deutschlandfunk Kultur", "talk", ["culture", "german", "music"], "Berlin, DE", "DE", "none", "https://www.deutschlandfunkkultur.de/",
  "German culture radio: talk, essays, and a wide range of music, from classical to electronic. In German.",
  ["https://st02.sslstream.dlf.de/dlf/02/128/mp3/stream.mp3"], lang="de", br=128)
S("dlf-nova", "Deutschlandfunk Nova", "eclectic", ["ideas", "indie", "german"], "Cologne, DE", "DE", "none", "https://www.deutschlandfunknova.de/",
  "German public radio for ideas, science and new music. In German.",
  ["https://st03.sslstream.dlf.de/dlf/03/128/mp3/stream.mp3"], lang="de", br=128)

FIP = "https://www.radiofrance.fr/fip"
for n, (name, grp, tags, desc) in {
    "fip": ("FIP", "eclectic", ["eclectic", "jazz", "world", "chanson"], "Paris's famous eclectic station: jazz, world, rock, electronica and chanson in a seamless mix, with short French announcements."),
    "fipjazz": ("FIP Jazz", "jazz", ["jazz"], "Jazz channel from FIP: classic and modern, little talk."),
    "fipgroove": ("FIP Groove", "jazz", ["soul", "funk", "groove"], "Soul, funk, R&B and hip-hop on FIP."),
    "fipworld": ("FIP Monde", "world", ["world"], "Music from around the world on FIP."),
    "fipelectro": ("FIP Electro", "electronic", ["electronic"], "Electronic music on FIP: ambient to club."),
    "fiprock": ("FIP Rock", "rock", ["rock"], "Rock on FIP, old and new."),
    "fipreggae": ("FIP Reggae", "world", ["reggae", "dub"], "Reggae, dub and ska on FIP."),
    "fipnouveautes": ("FIP Pop", "eclectic", ["new music", "pop"], "New releases and pop picks on FIP."),
}.items():
    S(n, name, grp, tags, "Paris, FR", "FR", "none", FIP, desc, [f"https://icecast.radiofrance.fr/{n}-hifi.aac", f"http://icecast.radiofrance.fr/{n}-hifi.aac"], lang="fr", br=192)
FM = "https://www.radiofrance.fr/francemusique"
S("francemusique", "France Musique", "classical", ["classical", "jazz", "french"], "Paris, FR", "FR", "none", FM,
  "Radio France's music station: classical, opera and jazz with French presenters. Lots of live concerts.",
  ["https://icecast.radiofrance.fr/francemusique-hifi.aac", "http://icecast.radiofrance.fr/francemusique-hifi.aac"], lang="fr", br=192)
S("fm-contemporaine", "France Musique La Contemporaine", "lab", ["contemporary", "new music"], "Paris, FR", "FR", "none", FM,
  "Contemporary classical, electro-acoustic and experimental composition from Radio France.",
  ["https://icecast.radiofrance.fr/francemusiquelacontemporaine-hifi.aac", "http://icecast.radiofrance.fr/francemusiquelacontemporaine-hifi.aac"], lang="fr", br=192)
S("fm-jazz", "France Musique La Jazz", "jazz", ["jazz"], "Paris, FR", "FR", "none", FM,
  "Non-stop jazz from Radio France.", ["https://icecast.radiofrance.fr/francemusiquelajazz-hifi.aac", "http://icecast.radiofrance.fr/francemusiquelajazz-hifi.aac"], lang="fr", br=192)
S("fm-classiqueplus", "France Musique Classique Plus", "classical", ["classical"], "Paris, FR", "FR", "none", FM,
  "Classical favourites with fewer interruptions.", ["https://icecast.radiofrance.fr/francemusiqueclassiqueplus-hifi.aac", "http://icecast.radiofrance.fr/francemusiqueclassiqueplus-hifi.aac"], lang="fr", br=192)
S("fm-concerts", "France Musique Concerts", "classical", ["classical", "live concert"], "Paris, FR", "FR", "none", FM,
  "Recorded and live concerts from Radio France's orchestras and festivals.",
  ["https://icecast.radiofrance.fr/francemusiqueconcertsradiofrance-hifi.aac", "http://direct.francemusique.fr/live/francemusiqueconcertsradiofrance-hifi.mp3"], lang="fr", br=192)

S("swiss-classic", "Radio Swiss Classic", "classical", ["classical"], "Bern, CH", "CH", "none", "https://www.radioswissclassic.ch/",
  "Classical music with almost no speech, selected for easy listening. Run by Swiss public broadcasting.",
  ["https://stream.srg-ssr.ch/m/rsc_de/mp3_128", "https://stream.srg-ssr.ch/srgssr/rsc_de/aac/96"], lang="de", br=128)
S("swiss-jazz", "Radio Swiss Jazz", "jazz", ["jazz"], "Lausanne, CH", "CH", "none", "https://www.radioswissjazz.ch/",
  "Jazz around the clock with minimal talk. Calm, polished and good for work.",
  ["https://stream.srg-ssr.ch/m/rsj/mp3_128", "https://stream.srg-ssr.ch/srgssr/rsj/aac/192"], lang="en", br=128)
S("swiss-pop", "Radio Swiss Pop", "eclectic", ["pop", "easy listening"], "Basel, CH", "CH", "none", "https://www.radioswisspop.ch/",
  "Easy pop and adult contemporary, nearly speech-free.", ["https://stream.srg-ssr.ch/m/rsp/mp3_128"], lang="en", br=128)
S("linn-jazz", "Linn Jazz", "jazz", ["jazz", "high bitrate"], "Glasgow, UK", "GB", "none", "https://www.linn.co.uk/",
  "Jazz from the hi-fi maker Linn, streamed at 320 kbit/s. Well recorded; a good listening test for the DAC.",
  ["http://radio.linn.co.uk:8000/autodj", "https://radio.linn.co.uk:8000/autodj"], br=320)
S("linn-classical", "Linn Classical", "classical", ["classical", "high bitrate"], "Glasgow, UK", "GB", "none", "https://www.linn.co.uk/",
  "Classical from the hi-fi maker Linn at 320 kbit/s.", ["http://radio.linn.co.uk:8004/autodj", "https://radio.linn.co.uk:8004/autodj"], br=320)
CZ = "https://www.concertzender.nl/"
S("cz-live", "Concertzender", "classical", ["classical", "jazz", "world"], "Netherlands", "NL", "none", CZ,
  "Dutch non-commercial music station: classical, jazz, world and experimental programmes. In Dutch, mostly just music.",
  ["https://streams.greenhost.nl:8080/live", "http://streams.greenhost.nl:8080/live"], lang="nl", br=256)
S("cz-baroque", "Concertzender Baroque", "classical", ["baroque"], "Netherlands", "NL", "none", CZ,
  "Baroque music, all day.", ["https://streams.greenhost.nl:8080/barok", "http://streams.greenhost.nl:8080/barok"], lang="nl", br=128)
S("cz-early", "Concertzender Early Music", "classical", ["early music", "medieval", "renaissance"], "Netherlands", "NL", "none", CZ,
  "Medieval and renaissance music.", ["https://streams.greenhost.nl:8080/oudemuziek", "http://streams.greenhost.nl:8080/oudemuziek"], lang="nl", br=128)
S("cz-jazz", "Concertzender Jazz", "jazz", ["jazz"], "Netherlands", "NL", "none", CZ,
  "Jazz in many styles.", ["https://streams.greenhost.nl:8080/jazz", "http://streams.greenhost.nl:8080/jazz"], lang="nl", br=256)

S("asp", "Ambient Sleeping Pill", "ambient", ["ambient", "sleep", "drone"], "United States", "US", "none", "https://www.stereoscenic.com/asp/",
  "Slow ambient and drone built for sleep, from a single listener-supported producer. Quiet, with almost no dynamics.",
  ["https://radio.stereoscenic.com/asp-h", "http://radio.stereoscenic.com/asp-h", "https://radio.stereoscenic.com/asp-s"], br=256)
S("mynoise-drone", "myNoise Drone Zone", "ambient", ["drone", "ambient"], "Belgium", "BE", "none", "https://mynoise.net/",
  "Drone and ambient channel from the myNoise sound-generator site.",
  ["https://dronezone-mynoise.radioca.st/stream", "http://dronezone-mynoise.radioca.st/stream"], br=160)
S("hirsch-chill", "Hirschmilch Chillout", "electronic", ["chillout", "downtempo"], "Germany", "DE", "none", "https://www.hirschmilch.de/",
  "Chillout from the Hirschmilch collective.", ["https://hirschmilch.de:7001/chillout.mp3", "http://hirschmilch.de:7000/chillout.mp3"], br=128)
S("hirsch-electro", "Hirschmilch Electronic", "electronic", ["electronic", "house"], "Germany", "DE", "none", "https://www.hirschmilch.de/",
  "Electronic and deep house.", ["http://hirschmilch.de:7000/electronic.aac", "https://hirschmilch.de:7001/electronic.aac"], br=128)
S("hirsch-psy", "Hirschmilch Psytrance", "electronic", ["psytrance"], "Germany", "DE", "none", "https://www.hirschmilch.de/",
  "Psytrance from the Hirschmilch collective.", ["http://hirschmilch.de:7000/psytrance.aac", "https://hirschmilch.de:7001/psytrance.aac"], br=128)
S("flux-chillhop", "FluxFM Chillhop", "electronic", ["chillhop", "lo-fi", "beats"], "Berlin, DE", "DE", None, "https://www.fluxfm.de/",
  "Chillhop and lo-fi beats from Berlin's FluxFM.", ["https://streams.fluxfm.de/Chillhop/mp3-320", "http://streams.fluxfm.de/Chillhop/mp3-320"], br=320)

S("noise-brown", "Brown Noise Radio", "tools", ["brown noise", "masking", "focus"], "UK", "GB", None, "https://uk1.internet-radio.com/",
  "Continuous brown noise for masking and focus. A low-bitrate stream, so it's not suitable for measurements.",
  ["https://uk1.internet-radio.com/proxy/brownnoise?mp=/stream", "http://uk1.internet-radio.com:8280/stream"], br=64)
S("noise-pink", "Pink Noise Radio", "tools", ["pink noise", "masking"], "UK", "GB", None, "https://uk1.internet-radio.com/",
  "Continuous pink noise for masking and quick room checks by ear. A low-bitrate stream, so it's not suitable for measurements.",
  ["https://uk1.internet-radio.com/proxy/pinknoise?mp=/stream", "http://uk1.internet-radio.com:8004/"], br=64)
S("noise-white", "White Noise Radio", "tools", ["white noise", "masking"], "UK", "GB", None, "https://uk1.internet-radio.com/",
  "Continuous white noise for masking and sleep. A low-bitrate stream, so it's not suitable for measurements.",
  ["https://uk1.internet-radio.com/proxy/whitenoise?mp=/stream", "http://uk1.internet-radio.com:8280/stream"], br=64)


# ---------------------------------------------------------------- tooling
def build_table():
    if not any(s["id"].startswith("soma-") for s in ST):
        soma()


def _probe(url):
    cmd = ["ffprobe", "-v", "error", "-rw_timeout", "9000000", "-user_agent", UA, "-select_streams", "a:0",
           "-show_entries", "stream=codec_name,sample_rate,channels,bit_rate:format=bit_rate", "-of", "json", url]
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=25)
    except subprocess.TimeoutExpired:
        return None
    if r.returncode != 0:
        return None
    try:
        j = json.loads(r.stdout)
    except ValueError:
        return None
    s = (j.get("streams") or [None])[0]
    if not s or not s.get("codec_name"):
        return None
    br = int(s.get("bit_rate") or j.get("format", {}).get("bit_rate") or 0) // 1000
    return dict(codec=s["codec_name"], br=br, rate=int(s.get("sample_rate") or 0), ch=int(s.get("channels") or 0))


CODEC = {"mp3": "MP3", "aac": "AAC", "flac": "FLAC", "opus": "Opus", "vorbis": "Vorbis", "pcm_s16le": "PCM"}


def candidates(st):
    """Candidate stream URLs, https first, then the listed order."""
    out = []
    for u in [u for u in st["urls"] if u.startswith("https://")] + [u for u in st["urls"] if not u.startswith("https://")]:
        if u not in out:
            out.append(u)
    return out


def cmd_probe(only):
    """ffprobe every candidate URL from this workstation. Plain http and non-443 ports are often
    blocked on a workstation network; the unit's own check (`pi-check`) decides what plays there."""
    os.makedirs(WORK, exist_ok=True)
    build_table()
    path = os.path.join(WORK, "probe.json")
    old = json.load(open(path)) if os.path.exists(path) else {}
    jobs = [(s["id"], u) for s in ST if not only or s["id"] in only for u in candidates(s)]
    with cf.ThreadPoolExecutor(10) as ex:
        for (i, u), p in zip(jobs, ex.map(lambda j: _probe(j[1]), jobs)):
            old.setdefault(i, {})[u] = p
            print(("ok   " if p else "fail ") + i, u, p or "")
    json.dump(old, open(path, "w"), indent=1)


def cmd_export():
    build_table()
    os.makedirs(WORK, exist_ok=True)
    path = os.path.join(WORK, "urls.json")
    json.dump({s["id"]: candidates(s) for s in ST}, open(path, "w"), indent=0)
    print("wrote", path, sum(len(candidates(s)) for s in ST), "urls")


def sniff(b):
    if b[:3] == b"ID3" or (len(b) > 1 and b[0] == 0xFF and (b[1] & 0xE0) == 0xE0 and (b[1] & 0x06) != 0):
        return "adts" if len(b) > 1 and (b[1] & 0xF6) == 0xF0 else "mp3"
    if b[:4] == b"OggS":
        return "ogg"
    if b[:4] == b"fLaC":
        return "flac"
    return ""


def cmd_pi_check(urls_file):
    """Run on the unit: stdlib only. Opens each URL with curl for a few seconds and checks that
    audio bytes arrive. Writes JSON {id: {url: {ok, ct, bytes, kind}}} to stdout."""
    import tempfile
    urls = json.load(open(urls_file))
    tmp = tempfile.mkdtemp()

    def one(job):
        i, n, u = job
        f = os.path.join(tmp, f"{i}-{n}")
        r = subprocess.run(["curl", "-sSL", "-m", "7", "--max-redirs", "5", "-A", UA, "-o", f, "-w", "%{http_code}|%{content_type}|%{size_download}", u],
                           capture_output=True, text=True)
        parts = (r.stdout or "").split("|")
        code, ct, size = (parts + ["", "", "0"])[:3]
        try:
            head = open(f, "rb").read(4096)
        except OSError:
            head = b""
        kind = sniff(head)
        # the first bytes of an Icecast/Shoutcast stream may be an ID3 tag or a metadata block
        ok = code == "200" and int(size or 0) >= 6000 and (ct.lower().startswith("audio/") or ct.lower().startswith("application/ogg") or kind != "")
        return i, u, dict(ok=ok, code=code, ct=ct, bytes=int(size or 0), kind=kind, err=(r.stderr or "").strip()[:80])

    jobs = [(i, n, u) for i, us in urls.items() for n, u in enumerate(us)]
    res = {}
    with cf.ThreadPoolExecutor(4) as ex:
        for i, u, d in ex.map(one, jobs):
            res.setdefault(i, {})[u] = d
    json.dump(res, sys.stdout, indent=0)


def curl(url, out=None, maxsize=2_000_000):
    cmd = ["curl", "-sSL", "-m", "15", "--max-redirs", "4", "--max-filesize", str(maxsize), "-A", "Mozilla/5.0 (compatible; " + UA + ")", url]
    if out:
        cmd += ["-o", out]
    r = subprocess.run(cmd, capture_output=True)
    return r.stdout if not out else (r.returncode == 0)


def good_logo(data):
    try:
        import io
        from PIL import Image
        im = Image.open(io.BytesIO(data))
        w, h = im.size
        return w >= 64 and h >= 64 and 0.6 <= w / h <= 1.7
    except Exception:
        return False


def find_logo(st):
    if st.get("logo"):
        d = curl(st["logo"])
        if d and good_logo(d):
            return st["id"], st["logo"]
    cands = []
    html = curl(st["home"], maxsize=600_000) if st.get("home") else b""
    h = html.decode("utf-8", "replace")
    base = st["home"]
    for m in re.finditer(r"<link[^>]+>", h, re.I):
        tag = m.group(0)
        if re.search(r'rel=["\'][^"\']*(apple-touch-icon|icon)', tag, re.I):
            href = re.search(r'href=["\']([^"\']+)', tag)
            if href:
                size = re.search(r'sizes=["\'](\d+)', tag)
                cands.append((0 if "apple" in tag.lower() else 1, -(int(size.group(1)) if size else 0), urllib.parse.urljoin(base, href.group(1))))
    for m in re.finditer(r"<meta[^>]+og:image[^>]+>", h, re.I):
        c = re.search(r'content=["\']([^"\']+)', m.group(0))
        if c:
            cands.append((2, 0, urllib.parse.urljoin(base, c.group(1))))
    for _, _, u in sorted(cands):
        d = curl(u)
        if d and good_logo(d):
            return st["id"], u
    # last resort: the favicon the public radio-browser directory holds for a station of this name
    try:
        q = urllib.parse.urlencode({"name": st["name"], "hidebroken": "true", "order": "votes", "reverse": "true", "limit": "8"})
        req = urllib.request.Request("https://de1.api.radio-browser.info/json/stations/search?" + q, headers={"User-Agent": UA})
        for r in json.load(urllib.request.urlopen(req, timeout=15)):
            u = r.get("favicon") or ""
            if u.startswith("http") and r.get("countrycode") == st["cc"]:
                d = curl(u)
                if d and good_logo(d):
                    return st["id"], u
    except Exception:
        pass
    return st["id"], None


def cmd_logos():
    build_table()
    path = os.path.join(WORK, "logos.json")
    old = json.load(open(path)) if os.path.exists(path) else {}
    todo = [s for s in ST if s["id"] not in old]
    with cf.ThreadPoolExecutor(8) as ex:
        for i, u in ex.map(find_logo, todo):
            old[i] = u
            print(("logo " if u else "none ") + i, u or "")
    json.dump(old, open(path, "w"), indent=1)


def cmd_write(pi_file):
    build_table()
    pr = json.load(open(os.path.join(WORK, "probe.json")))
    pi = json.load(open(pi_file))
    lp = os.path.join(WORK, "logos.json")
    logos = json.load(open(lp)) if os.path.exists(lp) else {}
    for s in ST:  # sibling channels share their network's logo
        if s["id"].startswith("wfmu-") and not logos.get(s["id"]):
            logos[s["id"]] = logos.get("wfmu")
        if s["id"].startswith("corecore-") and not logos.get(s["id"]):
            logos[s["id"]] = logos.get("corecore-1")
        if s["id"] == "soho-culture" and not logos.get(s["id"]):
            logos[s["id"]] = logos.get("soho-music")
        if s["id"] == "systrum-ssr2" and not logos.get(s["id"]):
            logos[s["id"]] = logos.get("systrum-ssr1")
        if s["id"] == "wavefarm-ta" and not logos.get(s["id"]):
            logos[s["id"]] = logos.get("wgxc")
    for i in NO_LOGO:
        logos[i] = None
    out, dropped = [], []
    for s in ST:
        pick = None
        for u in candidates(s):
            c = pi.get(s["id"], {}).get(u)
            if c and c["ok"]:
                pick = u
                break
        if not pick:
            dropped.append(s["id"])
            continue
        p = pr.get(s["id"], {}).get(pick)
        c = pi[s["id"]][pick]
        if p:
            codec, br = CODEC.get(p["codec"], p["codec"].upper()), p["br"] or s["br"]
        else:
            ct = c["ct"].lower()
            codec = "AAC" if "aac" in ct or c["kind"] == "adts" else "FLAC" if "flac" in ct or c["kind"] == "flac" else "Ogg" if "ogg" in ct or c["kind"] == "ogg" else "MP3"
            br = s["br"]
        rec = dict(id=s["id"], name=s["name"], group=s["group"], tags=s["tags"], place=s["place"], cc=s["cc"], lang=s["lang"],
                   ads=s["ads"], home=s["home"], desc=s["desc"], url=pick, codec=codec, br=br, logo=logos.get(s["id"]))
        if s.get("source"):
            rec["source"] = s["source"]
        out.append(rec)
    doc = dict(groups=[dict(id=i, name=n) for i, n in GROUPS if any(o["group"] == i for o in out)], stations=out)
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w") as f:
        json.dump(doc, f, ensure_ascii=False, indent=0, separators=(",", ":"))
        f.write("\n")
    print(f"wrote {len(out)} stations to {OUT}; dropped {len(dropped)}: {', '.join(dropped)}")


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[:1] == ["probe"]:
        only = set(a[2].split(",")) if a[1:2] == ["--only"] else None
        cmd_probe(only)
    elif a[:1] == ["logos"]:
        cmd_logos()
    elif a[:1] == ["export"]:
        cmd_export()
    elif a[:1] == ["pi-check"]:
        cmd_pi_check(a[1])
    elif a[:1] == ["write"]:
        cmd_write(a[1])
    else:
        print(__doc__)
