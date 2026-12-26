import unittest
from hashlib import sha256
from io import BytesIO
from zipfile import ZipFile

from assets import download_urls, verify_windows


TAG = "v1.2.3-rc.1"
NAME = "PG-Guard-1.2.3-rc.1-windows-x64.zip"
URL = f"https://github.com/liuguowei4/pg-guard/releases/download/{TAG}/{NAME}"


def build_zip(exe=b"fixture"):
    stream = BytesIO()
    with ZipFile(stream, "w") as archive:
        archive.writestr("bin/pg-guard.exe", exe)
        archive.writestr("LICENSE", b"test-license")
    return stream.getvalue()


def fixture(payload, name=NAME, checksum=None):
    digest = checksum or sha256(payload).hexdigest()
    files = {URL: payload, URL + ".sha256": f"{digest}  {name}\r\n".encode()}
    assets = [
        dict(name=url.rsplit("/", 1)[1], state="uploaded", browser_download_url=url,
             size=len(data), digest="sha256:" + sha256(data).hexdigest())
        for url, data in files.items()
    ]
    return dict(tag_name=TAG, assets=assets), files.__getitem__


class WindowsAssetTests(unittest.TestCase):
    def test_versioned_pair(self):
        self.assertEqual(download_urls(TAG), (URL, URL + ".sha256"))
        payload = build_zip()
        release, fetch = fixture(payload)
        release["assets"][0]["digest"] = None
        self.assertIn(sha256(payload).hexdigest(), verify_windows(release, fetch))

    def test_reject_bad_metadata_on_either_asset(self):
        for index in (0, 1):
            for field, value in (("name", "wrong"), ("state", "starter"), ("size", 1),
                                 ("browser_download_url", URL + ".old"), ("digest", "wrong")):
                with self.subTest(index=index, field=field), self.assertRaises(ValueError):
                    release, fetch = fixture(build_zip())
                    release["assets"][index][field] = value
                    verify_windows(release, fetch)

    def test_checksum_must_match_name_and_bytes(self):
        for invalid in (dict(name="different.zip"), dict(checksum="0" * 64)):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "sha256"):
                verify_windows(*fixture(build_zip(), **invalid))

    def test_zip_contents_even_when_checksum_matches(self):
        corrupt = build_zip().replace(b"test-license", b"bad!-license")
        for payload, error in ((corrupt, "LICENSE"), (build_zip(b""), "pg-guard.exe"),
                               (b"not a ZIP", "Cannot read")):
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                verify_windows(*fixture(payload))
