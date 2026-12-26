"""Validate the public Windows download without extracting or running it."""

import re
import zlib
from hashlib import sha256
from io import BytesIO
from zipfile import BadZipFile, ZipFile


def download_urls(tag: str) -> tuple[str, str]:
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._+-]*", tag):
        raise ValueError(f"Invalid release tag for Windows downloads: {tag!r}")
    filename = f"PG-Guard-{tag.removeprefix('v')}-windows-x64.zip"
    url = f"https://github.com/liuguowei4/pg-guard/releases/download/{tag}/{filename}"
    return url, url + ".sha256"


def _download(assets, url, fetch):
    name = url.rsplit("/", 1)[1]
    matches = [a for a in assets if a["name"] == name]
    if len(matches) != 1 or matches[0].get("state") != "uploaded":
        raise ValueError(f"Expected one uploaded release asset named {name}")
    asset = matches[0]
    if asset.get("browser_download_url") != url:
        raise ValueError(f"Incorrect release download URL for {name}, expected {url}")
    data = fetch(url)
    if len(data) != asset.get("size"):
        raise ValueError(f"{name} size mismatch: received {len(data)}, expected {asset.get('size')}")
    digest = sha256(data).hexdigest()
    if asset.get("digest") and asset["digest"].lower() != f"sha256:{digest}":
        raise ValueError(f"{name} SHA256 does not match GitHub's asset digest")
    return data, digest


def verify_windows(release: dict, fetch) -> str:
    url, checksum_url = download_urls(release["tag_name"])
    name = url.rsplit("/", 1)[1]
    payload, digest = _download(release["assets"], url, fetch)
    checksum, _ = _download(release["assets"], checksum_url, fetch)
    line = checksum.decode("utf-8-sig", errors="replace").strip()
    match = re.fullmatch(r"([a-fA-F0-9]{64})[ \t]+\*?" + re.escape(name), line)
    if not match:
        raise ValueError(f"{name}.sha256 must contain a single SHA256 entry for {name}")
    if match[1].lower() != digest:
        raise ValueError(f"{name}.sha256 does not match the downloaded ZIP (SHA256 {digest})")

    try:
        with ZipFile(BytesIO(payload)) as archive:
            entries = archive.infolist()
            executables = [f for f in entries if f.filename.rsplit("/", 1)[-1] == "pg-guard.exe"]
            if len(executables) != 1 or not executables[0].file_size:
                raise ValueError(f"{name} must contain one nonempty pg-guard.exe")
            bad_entry = archive.testzip()
            if bad_entry is not None:
                raise ValueError(f"{name} failed ZIP integrity check for {bad_entry!r}")
    except (BadZipFile, RuntimeError, EOFError, OSError, zlib.error) as exc:
        raise ValueError(f"Cannot read {name}: {exc}") from exc
    return f"{name} verified, {len(entries)} ZIP entries, SHA256 {digest}"
