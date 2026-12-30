"""Audit the actual public PG Guard demos and Windows downloads."""

import json
import os
import subprocess
import sys
import time
from functools import cache
from hashlib import sha256
from http.client import HTTPException
from pathlib import Path
from urllib.parse import urlsplit
from urllib.request import Request, urlopen

from assets import download_urls, verify_windows
from pages import SITE, check_page, frame_count

ROOT = Path(__file__).resolve().parents[2]
REPO = "liuguowei4/pg-guard"
API = f"https://api.github.com/repos/{REPO}/"
GITHUB = f"https://github.com/{REPO}/"


def fetch(url, accept="*/*"):
    request = Request(url, headers={"User-Agent": "pg-guard-link-check", "Accept": accept})
    token = os.getenv("GH_TOKEN")
    if token and url.startswith(API):
        request.add_unredirected_header("Authorization", f"Bearer {token}")
    for attempt in range(3):
        try:
            with urlopen(request, timeout=25) as response:
                if response.status != 200:
                    raise ValueError(f"{url} returned HTTP {response.status}")
                if urlsplit(url).path.endswith(".gif") and response.headers.get_content_type() != "image/gif":
                    raise ValueError(f"{url} returned {response.headers.get_content_type()}")
                return response.read()
        except (OSError, HTTPException) as error:
            if attempt == 2:
                raise ValueError(f"GET {url} failed: {error}") from error
            time.sleep(2 ** attempt)


def select_release(tag, get):
    # /releases/latest excludes pre-releases. Publishing checks that event's exact tag.
    if tag:
        download_urls(tag)  # Validate the tag before using it in an API path.
        release = get(f"releases/tags/{tag}")
        if release["tag_name"] != tag or release["draft"]:
            raise ValueError(f"Expected published release {tag}")
        return release
    public = [r for r in get("releases?per_page=100") if r["published_at"] and not r["draft"]]
    if not public:
        raise ValueError("No published releases found")
    return max(public, key=lambda r: r["published_at"])


@cache
def inspect_gif(url):
    data = fetch(url)
    try:
        frames = frame_count(data)
    except Exception as error:
        raise ValueError(f"Cannot decode {url}: {error}") from error
    print(f"  {url} ({frames} frames, {len(data)} bytes)")
    return sha256(data).digest()


def verify_page(markup, base, tag, *, website=False, release=False, compare=True, suffix=""):
    urls = check_page(markup, base, tag, website=website, release=release)
    for url in urls:
        digest = inspect_gif(url + suffix)
        if compare:
            path = ROOT / "docs/images" / url.rsplit("/", 1)[1]
            if digest != sha256(path.read_bytes()).digest():
                raise ValueError(f"GIF differs from checkout: {url}")
    return f"{len(urls)} animated GIFs and all {tag} ZIP and SHA256 links verified"


def verify_release_notes(tag):
    url = GITHUB + "releases/tag/" + tag
    # A release can pin recordings to earlier commits.
    return verify_page(fetch(url).decode(), url, tag, release=True, compare=False)


def verify_site(path, tag, published_branch):
    # A Pages deployment runs in parallel with this workflow. Poll for the new
    # bytes on the publishing branch, but never wait for a feature branch to deploy.
    base = SITE + path
    delays = (0, 10, 20, 30, 45, 60) if published_branch else (0,)
    for delay in delays:
        if delay:
            time.sleep(delay)
        try:
            suffix = f"?check={time.time_ns()}" if delay else ""
            html = fetch(base + suffix).decode("utf-8").replace("\r\n", "\n")
            if published_branch:
                if html != (ROOT / "docs" / path / "index.html").read_text("utf-8"):
                    raise ValueError(f"{base} does not match the checked-out HTML")
                if not path:
                    for file in ("site.js", "site.css"):
                        live = fetch(SITE + file + suffix).decode().replace("\r\n", "\n")
                        if live != (ROOT / "docs" / file).read_text("utf-8"):
                            raise ValueError(f"{SITE}{file} does not match the checkout")
            return verify_page(html, base, tag, website=True, compare=published_branch, suffix=suffix)
        except ValueError as error:
            if delay == delays[-1]:
                raise
            print(f"Waiting for Pages: {error}", flush=True)


def main():
    sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    event_tag = os.getenv("RELEASE_TAG")
    publish = bool(event_tag) or os.getenv("GITHUB_REF", "refs/heads/main") == "refs/heads/main"
    release = select_release(event_tag, lambda path: json.loads(fetch(API + path)))
    tag = release["tag_name"]
    download_urls(tag)
    print(f"Checking {sha} and {tag}", flush=True)
    errors = []
    summary = [f"### Demo and download checks for {tag}"]

    def run(name, check):
        try:
            message = check()
            summary.append(f"- ✅ {name} — {message}")
        except Exception as error:
            errors.append(name)
            summary.append(f"- ❌ {name} — {error}")
        print(summary[-1], flush=True)

    def readme(name):
        markup = fetch(API + f"contents/{name}?ref={sha}", "application/vnd.github.html+json")
        return verify_page(markup.decode(), GITHUB + f"raw/{sha}/", tag)

    for name in ("README.md", "README.zh-CN.md"):
        run(name, lambda: readme(name))
    run("Release notes", lambda: verify_release_notes(tag))
    run("Windows x64", lambda: verify_windows(release, fetch))
    for path in ("", "zh/"):
        run(SITE + path, lambda: verify_site(path, tag, publish))

    if os.getenv("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as file:
            print(*summary, sep="\n", file=file)
    return int(bool(errors))


if __name__ == "__main__":
    sys.exit(main())
