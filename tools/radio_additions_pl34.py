# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""Stations added in PL-34 (political talk left and right, Russian and Ukrainian stations, the
missing SomaFM channels), each tested with the console probe and a 15 s real play on the unit.
Ones that failed the play test carry a `blocked` reason and are listed marked Blocked.
`tools/radio-catalog.py write` appends these after its own table so a rebuild keeps them.
"""
# Each: id, name, group, tags, place, cc, lang, ads, fmt, home, desc, url, codec, br, source, blocked?
A = []
def add(id, name, group, tags, place, cc, lang, ads, fmt, home, desc, url, codec, br, source, blocked=None):
    r = dict(id=id, name=name, group=group, tags=tags, place=place, cc=cc, lang=lang, ads=ads, fmt=fmt, home=home, desc=desc, url=url, codec=codec, br=br, logo=None, source=source)
    if blocked:
        r["blocked"] = blocked
    A.append(r)

TALK = "Talk and news, scheduled shows"
MUSIC = "Continuous music channel"
add("live365-classic-deep-cuts", "Classic Deep Cuts", "rock", ["classic rock", "deep cuts", "70s", "80s"], "Live365, US", "US", "en", None, MUSIC,
    "https://live365.com/", "Classic rock album tracks beyond the usual hits, streamed on Live365.",
    "https://streaming.live365.com/a72496", "MP3", 0, "Live365 page")
add("tunein-antifa-laut", "Antifa (laut.fm)", "talk", ["antifa", "left", "politics", "unofficial"], "laut.fm, DE", "DE", "de", None, "DJ shows and talk, schedule varies",
    "https://laut.fm/antifa", "Community station on the laut.fm platform with anti-fascist politics, punk and talk. Not run by a broadcaster.",
    "https://laut.fm/antifa", "MP3", 0, "TuneIn")
add("antifafm", "Antifa FM", "talk", ["antifa", "left", "politics", "unofficial"], "Internet", "", "en", None, "Continuous music and talk",
    "https://antifafm.com/", "Internet station with anti-fascist politics and punk and alternative music.",
    "https://a12.asurahosting.com/listen/antifafm/radio.mp3", "MP3", 0, "Antifa FM site", "stops after a few seconds on this unit")
# Left / progressive
add("wbai", "WBAI 99.5", "talk", ["left", "progressive", "politics", "pacifica", "community", "official"], "New York, US", "US", "en", "pledge", TALK,
    "https://www.wbai.org/", "Pacifica's New York listener-supported station: progressive news, public affairs and community programmes.",
    "https://streaming.wbai.org/wbai_verizon", "MP3", 0, "Station site (WBAI)")
add("kpfk", "KPFK 90.7", "talk", ["left", "progressive", "politics", "pacifica", "community", "official"], "Los Angeles, US", "US", "en", "pledge", TALK,
    "https://www.kpfk.org/", "Pacifica's Los Angeles listener-supported station: progressive news, public affairs, arts and music.",
    "https://streams.pacifica.org:9000/kpfk_128", "MP3", 128, "Station site (Pacifica)")
add("kfcf", "KFCF 88.1", "talk", ["left", "progressive", "politics", "pacifica", "community", "official"], "Fresno, US", "US", "en", "pledge", TALK,
    "https://www.kfcf.org/", "Pacifica-affiliated community station in California's Central Valley: progressive talk and community programmes.",
    "https://stream.kfcf.org:8443/128", "MP3", 128, "Station site (KFCF)")
add("democracy-now", "Democracy Now!", "talk", ["left", "progressive", "politics", "news", "official"], "New York, US", "US", "en", None, "Daily one-hour news programme, repeated",
    "https://www.democracynow.org/", "Independent daily news hour with a progressive, grassroots point of view.",
    "http://mpeg.democracynow.org:8000/stream-64", "MP3", 64, "Station site (Democracy Now!)")
add("progressive-voices", "Progressive Voices", "talk", ["left", "progressive", "politics", "talk", "unofficial"], "US", "US", "en", None, TALK,
    "https://tunein.com/", "Progressive talk network carrying liberal and left-leaning talk shows.",
    "https://tunein.cdnstream1.com/3549_128.mp3", "MP3", 128, "TuneIn")
# Right / conservative
add("fox-news-radio", "Fox News Radio", "talk", ["right", "conservative", "politics", "news", "official"], "New York, US", "US", "en", None, "News headlines, updates and conservative talk",
    "https://radio.foxnews.com/", "Fox News' radio network: news updates and conservative talk programming.",
    "https://live.amperwave.net/direct/foxnewsradio-foxnewsradioaac-imc?source=fnr.web", "AAC", 0, "Station site (Fox News Radio)")
add("blaze-radio", "Blaze Radio", "talk", ["right", "conservative", "politics", "talk", "official"], "Irving, US", "US", "en", None, TALK,
    "https://www.theblaze.com/radio", "TheBlaze's conservative talk radio network.",
    "https://playerservices.streamtheworld.com/api/livestream-redirect/BLZE_1.mp3", "MP3", 0, "Station site (TheBlaze)")
add("salem-news", "Salem News Channel (relay)", "talk", ["right", "conservative", "politics", "news", "unofficial"], "US", "US", "en", None, "News and conservative talk",
    "https://www.salemnewschannel.com/", "Salem Media's conservative news and talk, heard here through a third-party relay.",
    "https://tc1.bahamatel.net:7928/;?type=http&nocache=6029555", "MP3", 0, "Radio Browser (third-party relay)")
add("wabc", "WABC 770", "talk", ["right", "conservative", "politics", "talk", "official"], "New York, US", "US", "en", None, TALK,
    "https://wabcradio.com/", "New York talk station with conservative and news talk hosts.",
    "https://playerservices.streamtheworld.com/api/livestream-redirect/WABCAM.mp3", "MP3", 0, "Station site (WABC)")
add("red-state-talk", "Red State Talk Radio", "talk", ["right", "conservative", "politics", "talk", "unofficial"], "US", "US", "en", None, TALK,
    "https://www.radio.co/", "Conservative talk radio streamed on the radio.co platform.",
    "https://s2.radio.co/s572ad25f7/listen", "MP3", 0, "Radio Browser")
add("patriot-1360", "Patriot 1360", "talk", ["right", "conservative", "politics", "talk", "official"], "US", "US", "en", None, TALK,
    "https://www.iheart.com/", "Conservative talk station carried on iHeartRadio.",
    "https://ample.revma.ihrhls.com/zc249", "AAC", 0, "iHeartRadio")
add("kstar-talk", "K-Star Talk Radio", "talk", ["right", "conservative", "politics", "talk", "unofficial"], "Internet", "US", "en", None, TALK,
    "https://www.radioboss.fm/", "Conservative talk streamed through RadioBOSS.",
    "https://c23.radioboss.fm/stream/204", "MP3", 0, "Radio Browser")
# Russia
RU = "Russia"
add("ru-vesti-fm", "Vesti FM", "talk", ["news", "talk", "state", "official"], "Moscow, Russia", "RU", "ru", None, "Rolling news and talk",
    "https://radiovesti.ru/", "State broadcaster VGTRK's rolling news and talk station.",
    "https://icecast-vgtrk.cdnvideo.ru/vestifm_aac_64kbps", "AAC", 64, "Station site (VGTRK)")
add("ru-mayak", "Radio Mayak", "talk", ["news", "talk", "state", "official"], "Moscow, Russia", "RU", "ru", None, TALK,
    "https://radiomayak.ru/", "VGTRK's news, talk and music station.",
    "http://icecast.vgtrk.cdnvideo.ru/mayakfm_mp3_192kbps", "MP3", 192, "Station site (VGTRK)")
add("ru-radio-rossii", "Radio Rossii", "talk", ["news", "talk", "culture", "state", "official"], "Moscow, Russia", "RU", "ru", None, TALK,
    "https://www.radiorus.ru/", "VGTRK's national general station: news, talk, culture and music.",
    "http://icecast.vgtrk.cdnvideo.ru/rrzonam_mp3_128kbps", "MP3", 128, "Station site (VGTRK)")
add("ru-echo", "Echo (Ekho Moskvy online)", "talk", ["news", "talk", "independent", "official"], "Online", "RU", "ru", None, TALK,
    "https://echofm.online/", "The online continuation of the Echo of Moscow talk station, run by former staff outside Russia.",
    "https://i1.echofm.online:8443/stream", "MP3", 0, "Station site (Echo)")
add("ru-kommersant", "Kommersant FM", "talk", ["news", "business", "talk", "official"], "Moscow, Russia", "RU", "ru", None, "Business and news talk",
    "https://www.kommersant.ru/fm", "Business news and talk from the Kommersant publishing house.",
    "https://kommersant77.hostingradio.ru:8085/kommersant128.mp3", "MP3", 128, "Station site (Kommersant)")
add("ru-sputnik", "Sputnik (Voice of Russia stream)", "talk", ["news", "talk", "state", "official"], "Moscow, Russia", "RU", "ru", None, TALK,
    "https://ria.ru/", "State news agency Rossiya Segodnya's Sputnik radio, Russian service.",
    "https://icecast-rian.cdnvideo.ru/voicerushi", "MP3", 0, "Station site (RIA Novosti / Sputnik)")
add("ru-govorit-moskva", "Govorit Moskva", "talk", ["news", "talk", "official"], "Moscow, Russia", "RU", "ru", None, TALK,
    "https://govoritmoskva.ru/", "Moscow news and talk station.",
    "https://media.govoritmoskva.ru/radio/rufm.mp3", "MP3", 0, "Station site (Govorit Moskva)")
add("ru-rusradio", "Russkoe Radio", "pop", ["pop", "russian pop", "official"], "Moscow, Russia", "RU", "ru", None, MUSIC,
    "https://rusradio.ru/", "Russian pop hits.",
    "https://rusradio.hostingradio.ru/rusradio96.aacp", "AAC", 96, "Station site (Russkoe Radio)")
add("ru-nashe", "Nashe Radio", "rock", ["rock", "russian rock", "official"], "Moscow, Russia", "RU", "ru", None, MUSIC,
    "https://www.nashe.ru/", "Russian rock.",
    "http://nashe1.hostingradio.ru/nashe-128.mp3", "MP3", 128, "Station site (Nashe Radio)")
add("ru-europa-plus", "Europa Plus", "pop", ["pop", "hits", "official"], "Moscow, Russia", "RU", "ru", None, MUSIC,
    "https://europaplus.ru/", "Pop and dance hits.",
    "http://ep128server.streamr.ru:8030/ep128", "MP3", 128, "Station site (Europa Plus)")
add("ru-retro", "Retro FM", "pop", ["oldies", "retro", "80s", "90s", "official"], "Moscow, Russia", "RU", "ru", None, MUSIC,
    "https://retrofm.ru/", "Soviet and international hits of the 70s to 90s.",
    "http://retroserver.streamr.ru:8043/retro128", "MP3", 128, "Station site (Retro FM)")
# Ukraine
add("ua-radio-nv", "Radio NV", "talk", ["news", "talk", "independent", "official"], "Kyiv, Ukraine", "UA", "uk", None, TALK,
    "https://radio.nv.ua/", "Independent Ukrainian news and talk station.",
    "http://91.218.212.84:8000/radionv.mp3", "MP3", 0, "Station site (Radio NV)", "did not start playing on this unit")
add("ua-ukrainske-radio", "Ukrainske Radio (UR1)", "talk", ["news", "talk", "culture", "state", "official"], "Kyiv, Ukraine", "UA", "uk", None, TALK,
    "https://ukr.radio/", "Ukraine's public broadcaster, first channel: news, talk and culture.",
    "http://91.218.213.49:8000/ur1-mp3", "MP3", 0, "Station site (Suspilne)")
add("ua-hromadske", "Hromadske Radio", "talk", ["news", "talk", "independent", "official"], "Kyiv, Ukraine", "UA", "uk", None, TALK,
    "https://hromadske.radio/", "Independent, community-funded Ukrainian news and talk.",
    "http://91.218.212.67:8000/stream-ps-hi", "MP3", 0, "Station site (Hromadske Radio)")
add("ua-pryamiy", "Priamyi FM", "talk", ["news", "talk", "official"], "Kyiv, Ukraine", "UA", "uk", None, TALK,
    "https://prm.ua/", "Ukrainian news and talk radio.",
    "https://cast.mediaonline.net.ua/prmfm320", "MP3", 320, "Station site (Priamyi)")
add("ua-yedyni-novyny", "Yedyni Novyny (United News)", "talk", ["news", "talk", "official"], "Kyiv, Ukraine", "UA", "uk", None, "Rolling news",
    "https://radioplayer.ua/", "The national joint news broadcast, carried on the Radioplayer Ukraine platform.",
    "https://online-news.radioplayer.ua/RadioNews", "MP3", 0, "Radioplayer Ukraine")
add("ua-radio-24", "Radio 24", "talk", ["news", "talk", "official"], "Kyiv, Ukraine", "UA", "uk", None, TALK,
    "https://radio24.ua/", "Ukrainian news and talk station.",
    "http://lux.radio.tvstitch.com/kyiv/max_adv_sd", "AAC", 0, "Station site (Radio 24)")
add("ua-kiss-fm", "Kiss FM Ukraine", "pop", ["pop", "dance", "hits", "official"], "Kyiv, Ukraine", "UA", "uk", None, MUSIC,
    "https://www.kissfm.ua/", "Dance and pop hits.",
    "https://online.kissfm.ua/KissFM_HD", "MP3", 0, "Station site (Kiss FM)")
add("ua-hit-fm", "Hit FM Ukraine", "pop", ["pop", "hits", "official"], "Kyiv, Ukraine", "UA", "uk", None, MUSIC,
    "https://www.hitfm.ua/", "Pop hits.",
    "https://online.hitfm.ua/HitFM_HD", "MP3", 0, "Station site (Hit FM)", "stops after a few seconds on this unit")
add("ua-nashe-radio", "Nashe Radio Ukraine", "rock", ["rock", "official"], "Kyiv, Ukraine", "UA", "uk", None, MUSIC,
    "https://www.nasheradio.ua/", "Ukrainian and international rock.",
    "http://online.nasheradio.ua/NasheRadio", "MP3", 0, "Station site (Nashe Radio)", "stopped before 15 s of playback on this unit (played 13.6 s)")
add("ua-lux-fm", "Lux FM", "pop", ["pop", "hits", "official"], "Kyiv, Ukraine", "UA", "uk", None, MUSIC,
    "https://lux.fm/", "Ukrainian and international pop hits.",
    "http://lux.radio.tvstitch.com/kyiv/lux_adv_sd", "AAC", 0, "Station site (Lux FM)")
# SomaFM channels missing from the catalog (SomaFM API channels.json)
SOMA_LOGO = "https://api.somafm.com/logos/256/{}256.{}?v={}"
for cid, title, grp, tags, desc, ext, v in [
    ("chillits", "Chillits Radio", "eclectic", ["chill", "live"], "Celebrating 25 years of music, chilling and camping.", "png", "1772560615"),
    ("christmas", "Christmas Lounge", "jazz", ["holiday", "seasonal", "lounge"], "Chilled holiday grooves and classic winter lounge tracks. Kid and parent safe.", "png", "1342304089"),
    ("deptstore", "Department Store Christmas", "pop", ["holiday", "seasonal", "elevator"], "Holiday elevator music from a more innocent time.", "png", "1576736359"),
    ("jollysoul", "Jolly Ol' Soul", "jazz", ["holiday", "seasonal", "soul"], "Where we cut right to the soul of the season.", "png", "1417386956"),
    ("live", "SomaFM Live", "eclectic", ["live", "specials"], "Special live events and rebroadcasts of past live events.", "png", "1782343535"),
    ("scanner", "SF Police Scanner", "noise", ["scanner", "live"], "San Francisco public-safety scanner feed.", "png", "1674935912"),
    ("specials", "SomaFM Specials", "eclectic", ["specials", "eclectic"], "Rotating special programmes: Afternoon Jazz, Wavepool, DubX, The Surf Report and more.", "png", "1674947103"),
    ("xmasinfrisko", "Xmas in Frisko", "eclectic", ["holiday", "seasonal", "eclectic"], "SomaFM's wacky and eclectic holiday mix. Not for the easily offended.", "jpg", "1444422142"),
    ("xmasrocks", "Christmas Rocks!", "rock", ["holiday", "seasonal", "indie", "alternative"], "An indie and alternative holiday season.", "png", "1351794707"),
]:
    add("soma-" + cid, "SomaFM " + title, grp, tags, "San Francisco, US", "US", "en", "none", "24/7 curated channel, no ad breaks",
        "https://somafm.com/" + cid + "/", desc + " SomaFM is an independent, listener-supported network run from San Francisco, with no advertising.",
        f"https://ice6.somafm.com/{cid}-128-mp3", "MP3", 128, "SomaFM API (channels.json)")
    A[-1]["logo"] = SOMA_LOGO.format(cid, ext, v)
