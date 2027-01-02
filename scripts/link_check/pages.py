"""Shared checks for GitHub-rendered Markdown and the two GitHub Pages documents."""

import re
from collections import Counter
from html.parser import HTMLParser
from io import BytesIO
from urllib.parse import urljoin, urlsplit

from PIL import Image, ImageSequence

from assets import download_urls

SITE = "https://liuguowei4.github.io/pg-guard/"
V03_DEMOS = {
    "guard": "sql-guard.gif",
    "impact": "impact-estimate.gif",
    "rollback": "transaction-rollback.gif",
    "draft": "draft-diff.gif",
    "schema": "schema-explorer.gif",
    "completion": "column-completion.gif",
}
V04_DEMOS = {
    **V03_DEMOS,
    "unlock": "prod-unlock.gif",
    "thresholds": "row-thresholds.gif",
    "review": "prod-review.gif",
}
DEMOS = {
    **V04_DEMOS,
    "sessions": "session-monitor.gif",
    "locks": "lock-chain.gif",
    "risk": "transaction-risk.gif",
    "comparison": "impact-comparison.gif",
}

# Released notes can predate their own demos. Only accept complete prior sets.
HISTORICAL_SETS = {
    "v0.3.0": (V03_DEMOS, V04_DEMOS),
    "v0.4.0": (V03_DEMOS, V04_DEMOS),
    "v0.5.0": (V04_DEMOS,),
}


class Page(HTMLParser):
    def __init__(self, markup):
        super().__init__()
        self.links = []
        self.images = []
        self.feed(markup)
        self.close()

    def handle_starttag(self, tag, attrs):
        attr = dict(attrs)
        if tag == "a":
            self.links.append(attr.get("href") or "")
        elif tag == "img":
            self.images.append(attr)


def check_page(markup, base, tag, *, website=False, release=False):
    """Return the actual GIF URLs only after validating every link and its target."""
    page = Page(markup)
    downloads = [href for href in page.links
                 if "/releases/download/" in href or href.endswith((".zip", ".sha256"))]
    expected = list(download_urls(tag)) * (2 if website else 1)
    if Counter(downloads) != Counter(expected):
        raise ValueError(f"Expected {expected}, found {downloads}")

    if website:
        gifs = [(img.get("id"), urljoin(base, img["data-gif"]))
                for img in page.images if "data-gif" in img]
        expected = {"demo-" + key: SITE + "images/" + name for key, name in DEMOS.items()}
        if Counter(gifs) != Counter(expected.items()):
            raise ValueError(f"Expected demo images {expected}, found {gifs}")
        fallback = [urljoin(base, href) for href in page.links if href.endswith(".gif")]
        if Counter(fallback) != Counter(expected.values()):
            raise ValueError(f"Incorrect fallback GIF links: {fallback}")
        return list(expected.values())

    urls = [urljoin(base, img["src"]) for img in page.images
            if img.get("src") and urlsplit(img["src"]).path.endswith(".gif")]
    names = Counter(urlsplit(url).path.rsplit("/", 1)[-1] for url in urls)
    required = Counter(DEMOS.values())
    earlier = release and any(names == Counter(demos.values()) for demos in HISTORICAL_SETS.get(tag, ()))
    if names != required and not earlier:
        missing = sorted((required - names).elements())
        extra = sorted((names - required).elements())
        raise ValueError(f"Missing GIFs: {missing}. Duplicate or unexpected GIFs: {extra}")
    for url in urls:
        if not re.fullmatch(
            r"https://(?:github\.com/liuguowei4/pg-guard/raw|raw\.githubusercontent\.com/liuguowei4/pg-guard)"
            r"/[\w.+-]+/docs/images/[\w-]+\.gif", url
        ):
            raise ValueError(f"Expected a GIF from this repository, found {url}")
    return urls


def frame_count(data):
    if not data.endswith(b";"):
        raise ValueError("Missing GIF trailer")
    with Image.open(BytesIO(data), formats=["GIF"]) as image:
        count = 0
        for frame in ImageSequence.Iterator(image):
            frame.load()
            count += 1
        if count < 2:
            raise ValueError("Static image instead of an animated GIF")
        return count
