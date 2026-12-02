#!/usr/bin/env python3
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""Collect candidate stations from public listings into tools/radio-sources/*.json.

    tools/radio-import.py jazz        internet-radio.com/stations/jazz (every page, via its "load more" endpoint)
    tools/radio-import.py wiki FILE   resolve the items of Wikipedia's "List of internet radio stations"
                                      (FILE = the saved article HTML) to streams through radio-browser.info

Both write candidate files only. `tools/radio-catalog.py` merges them, checks every URL from the unit
and writes the catalog. Requests are serial and slow on purpose.
"""
import html
import json
import os
import re
import sys
import time
import urllib.parse
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "tools/radio-sources")
UA = "trillium-base-radio-catalog/1"
RB = ["https://de1.api.radio-browser.info", "https://de2.api.radio-browser.info"]


def get(url, timeout=25):
    return urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": UA}), timeout=timeout).read().decode("utf-8", "replace")


def rb(path, **q):
    last = None
    for host in RB:
        try:
            return json.loads(get(host + path + "?" + urllib.parse.urlencode(q), 20))
        except Exception as e:  # try the next mirror
            last = e
    raise last


# ---------------------------------------------------------------- internet-radio.com jazz
def jazz():
    base = "https://www.internet-radio.com/stations/jazz/"
    pages = [get(base + "?size=100")]
    off = 100
    while off < 2000:
        h = get(f"{base}more/?offset={off}&sort=featured&size=100")
        if 'class="station-row' not in h:
            break
        pages.append(h)
        off += 100
        time.sleep(0.4)
    out, seen = [], set()
    for h in pages:
        for blk in re.split(r'<tr class="station-row', h)[1:]:
            def g(p):
                m = re.search(p, blk, re.S)
                return m.group(1) if m else ""
            url = html.unescape(g(r'data-stream-url="([^"]*)"'))
            if not url or url in seen:
                continue
            seen.add(url)
            gs = re.search(r"Genres:(.*?)</div>", blk, re.S)
            genres = [html.unescape(x.strip()) for x in re.findall(r"<(?:a|span)[^>]*>([^<]+)</(?:a|span)>", gs.group(1))] if gs else []
            out.append(dict(page=g(r'data-station-page="([^"]*)"'), name=html.unescape(g(r'data-title="([^"]*)"')).strip(),
                            url=url, fallback=html.unescape(g(r'data-fallback-url="([^"]*)"')),
                            br=int(g(r"(\d+) kbps") or 0), listeners=int(g(r"(\d+) listeners") or 0), genres=genres))
    os.makedirs(SRC, exist_ok=True)
    json.dump(out, open(os.path.join(SRC, "internet-radio-jazz.json"), "w"), indent=0, ensure_ascii=False)
    print(len(out), "jazz stations")


# ---------------------------------------------------------------- Wikipedia list
NOT_STATIONS = {  # services, apps, directories and defunct names: no live stream to list
    "8tracks.com", "amazon music", "aol radio", "apple music", "apple music 1", "deezer", "google play music", "last.fm", "libre.fm",
    "live365", "livexlive", "meemix", "musicovery", "pandora radio", "playlist.com", "radioio", "radionomy", "radio garden", "rara.com",
    "rhapsody", "shoutcast", "spotify", "stitcher radio", "yahoo! music radio", "virtualdj radio", "ananova", "ame info", "woxy.com",
    "bbc local radio – england and the channel islands", "radio netherlands", "groovera",
}
STOP = {"fm", "am", "radio", "hd", "hd2", "hd3", "live", "stream", "online", "the", "mhz", "net", "com", "internet", "station"}


def norm(s):
    s = html.unescape(s).lower()
    s = re.sub(r"\(.*?\)", " ", s)
    s = s.replace("&", " and ")
    return re.sub(r"[^a-z0-9]+", " ", s).strip()


def words(s):
    return [w for w in norm(s).split() if w]


def match(item_name, cand_name):
    """Strict: every word of the listed name appears in order in the directory name, and the directory
    name adds nothing but frequencies and generic words."""
    a, b = words(item_name), words(cand_name)
    if not a or not b:
        return False
    j = 0
    for w in b:
        if j < len(a) and w == a[j]:
            j += 1
    if j < len(a):
        return False
    extra = [w for w in b if w not in a]
    return all(w in STOP or re.fullmatch(r"\d+(\.\d+)?", w) for w in extra)


def wiki(path):
    t = open(path, errors="replace").read()
    s = t.find("mw-content-text")
    e = t.find('id="catlinks"')
    parts = re.split(r"(<h[23][^>]*>.*?</h[23]>)", t[s:e], flags=re.S)
    sec, items = "", []
    for p in parts:
        if re.match(r"<h[23]", p):
            sec = re.sub("<[^>]+>", "", html.unescape(p)).replace("[edit]", "").strip()
            continue
        for it in re.findall(r"<li>(.*?)</li>", p, re.S):
            txt = re.sub(r"<[^>]+>", "", html.unescape(it)).strip()
            if txt and sec not in ("See also", "References", "External links"):
                href = (re.findall(r'href="(https://en\.wikipedia\.org/wiki/[^"#]+)"', it) or [""])[0]
                items.append(dict(section=sec, text=txt, wiki=href))
    out = []
    for n, it in enumerate(items):
        full = it["text"]
        name = re.split(r"\s+[–-]\s+", full)[0].strip()
        name = re.sub(r"\s*\((?:AM|FM|radio station)\)\s*$", "", name).strip()
        name = re.split(r",| and sister", name)[0].strip()
        rec = dict(section=it["section"], listed=full, name=name, wiki=it["wiki"])
        if norm(name) in NOT_STATIONS or norm(full) in NOT_STATIONS:
            rec["skip"] = "not a single live station (service, app, directory or defunct)"
            out.append(rec)
            continue
        try:
            rows = rb("/json/stations/search", name=name, hidebroken="true", order="votes", reverse="true", limit="25")
        except Exception as e:
            rec["skip"] = "directory lookup failed: " + str(e)[:60]
            out.append(rec)
            continue
        hits = [r for r in rows if match(name, r.get("name") or "") and (r.get("url_resolved") or r.get("url"))
                and (r.get("lastcheckok") in (1, True))]
        if not hits:
            rec["skip"] = "no confident match in the radio-browser directory"
        else:
            r = hits[0]
            rec["rb"] = dict(name=r["name"].strip(), url=r.get("url_resolved") or r.get("url"), codec=r.get("codec"), br=r.get("bitrate"),
                             cc=r.get("countrycode"), state=r.get("state"), lang=r.get("language"), tags=r.get("tags"),
                             home=r.get("homepage"), favicon=r.get("favicon"), votes=r.get("votes"))
            rec["alts"] = [x.get("url_resolved") or x.get("url") for x in hits[1:3]]
        out.append(rec)
        if n % 25 == 0:
            print(n, "/", len(items), flush=True)
        time.sleep(0.25)
    os.makedirs(SRC, exist_ok=True)
    json.dump(out, open(os.path.join(SRC, "wikipedia-list.json"), "w"), indent=0, ensure_ascii=False)
    print(len(out), "items;", sum(1 for o in out if "rb" in o), "with a candidate stream")


def jazz_details():
    """Add each station's own website (from its internet-radio.com page) and, when the public
    radio-browser directory lists the same stream, its country, state and language."""
    path = os.path.join(SRC, "internet-radio-jazz.json")
    rows = json.load(open(path))
    for n, r in enumerate(rows):
        if r.get("detail"):
            continue
        r["detail"] = True
        if r.get("page"):
            try:
                h = get(f"https://www.internet-radio.com/station/{r['page']}/", 20)
                m = re.search(r"Website\s*</[^>]+>\s*<[^>]+>\s*<a[^>]+href=\"([^\"]+)\"", h, re.S) or re.search(r'<a[^>]+href="(https?://[^"]+)"[^>]*rel="[^"]*nofollow', h)
                if m:
                    r["home"] = html.unescape(m.group(1))
            except Exception:
                pass
            time.sleep(0.25)
        for u in (r["url"], r.get("fallback") or ""):
            if not u:
                continue
            try:
                hit = rb("/json/stations/byurl", url=u)
            except Exception:
                hit = []
            if hit:
                x = hit[0]
                r["rb"] = dict(cc=x.get("countrycode"), state=x.get("state"), lang=x.get("language"), home=x.get("homepage"), favicon=x.get("favicon"))
                break
            time.sleep(0.2)
        if n % 25 == 0:
            print(n, "/", len(rows), flush=True)
            json.dump(rows, open(path, "w"), indent=0, ensure_ascii=False)
    json.dump(rows, open(path, "w"), indent=0, ensure_ascii=False)
    print("details done")


CALLSIGN = re.compile(r"^[KWC][A-Z]{2,3}(?:-(?:FM|AM|TV))?$|^D[WZ][A-Z]{2}(?:-FM|-AM)?$|^[0-9]{1,2}[A-Z]{2,4}$")
STREAM_RE = re.compile(r"""https?://[^"'\s<>\\)]+?\.(?:mp3|aac|pls|m3u|ogg|opus)(?:\?[^"'\s<>\\)]*)?|https?://[^"'\s<>\\)]+:\d{4,5}/[^"'\s<>\\)]*""", re.I)


def official_site(wiki_url):
    try:
        h = get(wiki_url, 20)
    except Exception:
        return ""
    box = h[h.find('class="infobox'):][:20000]
    m = re.search(r'infobox-label[^>]*>\s*Website\s*</th>\s*<td[^>]*>.*?href="(https?://[^"]+)"', box, re.S)
    return html.unescape(m.group(1)) if m else ""


def site_streams(site):
    """Direct stream links a station's own pages expose (home page, then a 'listen' page)."""
    found, seen = [], set()
    try:
        h = get(site, 15)
    except Exception:
        return found
    pages = [h]
    for m in re.finditer(r'<a[^>]+href="([^"#]+)"[^>]*>\s*(?:<[^>]+>\s*)*(?:listen|live|stream|player)', h, re.I):
        pages.append(urllib.parse.urljoin(site, html.unescape(m.group(1))))
        break
    for pg in pages[:2]:
        body = pg if pg.lstrip().startswith("<") or "\n" in pg[:200] else ""
        if not body:
            try:
                body = get(pg, 15)
            except Exception:
                continue
        for u in STREAM_RE.findall(body.replace("\\/", "/")):
            u = html.unescape(u)
            if u not in seen and "m3u8" not in u and not re.search(r"\.(?:jpg|png|gif|css|js)\b", u):
                seen.add(u)
                found.append(u)
    return found[:4]


def wiki2():
    """Second pass over the entries the strict pass could not place: the callsign-style names
    (WXPN, KEXP …) and names the directory spells differently, then the station's own website."""
    path = os.path.join(SRC, "wikipedia-list.json")
    rows = json.load(open(path))
    todo = [r for r in rows if str(r.get("skip", "")).startswith(("no confident", "directory lookup")) and not r.get("pass2")]
    for n, r in enumerate(todo):
        r["pass2"] = True
        name = r["name"]
        core = re.sub(r"-(FM|AM|TV)$", "", name.upper()).strip()
        q = core if CALLSIGN.match(name.upper().strip()) else name
        hits = []
        try:
            rows_rb = rb("/json/stations/search", name=q, hidebroken="true", order="votes", reverse="true", limit="40")
        except Exception:
            rows_rb = []
        want = set(words(q)) - STOP
        for x in rows_rb:
            have = set(words(x.get("name") or ""))
            ok_url = (x.get("url_resolved") or x.get("url") or "")
            if not want or not want <= have or x.get("lastcheckok") not in (1, True) or ".m3u8" in ok_url or x.get("hls"):
                continue
            if CALLSIGN.match(name.upper().strip()):
                cc = x.get("countrycode")
                lead = name.upper()[0]
                if (lead in "KW" and cc != "US") or (lead == "C" and cc != "CA"):
                    continue
            elif len(have - want - STOP) > 3:
                continue
            hits.append(x)
        if hits:
            x = hits[0]
            r["rb"] = dict(name=x["name"].strip(), url=x.get("url_resolved") or x.get("url"), codec=x.get("codec"), br=x.get("bitrate"),
                           cc=x.get("countrycode"), state=x.get("state"), lang=x.get("language"), tags=x.get("tags"),
                           home=x.get("homepage"), favicon=x.get("favicon"), votes=x.get("votes"), how="directory, relaxed match")
            r["alts"] = [y.get("url_resolved") or y.get("url") for y in hits[1:3]]
            r.pop("skip", None)
        elif r.get("wiki"):
            site = official_site(r["wiki"])
            urls = site_streams(site) if site else []
            if urls:
                r["site"] = site
                r["site_urls"] = urls
                r["skip"] = "stream found on the station's own website (to be probed)"
            else:
                r["site"] = site
                r["skip"] = "no direct stream in the directory or on the station's website"
        time.sleep(0.25)
        if n % 20 == 0:
            print(n, "/", len(todo), flush=True)
            json.dump(rows, open(path, "w"), indent=0, ensure_ascii=False)
    json.dump(rows, open(path, "w"), indent=0, ensure_ascii=False)
    print("pass 2:", sum(1 for r in todo if "rb" in r), "from the directory;", sum(1 for r in todo if r.get("site_urls")), "from sites;", sum(1 for r in todo if "rb" not in r and not r.get("site_urls")), "none")


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[:1] == ["jazz"]:
        jazz()
    elif a[:1] == ["wiki2"]:
        wiki2()
    elif a[:1] == ["jazz-details"]:
        jazz_details()
    elif a[:1] == ["wiki"] and len(a) > 1:
        wiki(a[1])
    else:
        print(__doc__)
