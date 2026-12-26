import unittest
from io import BytesIO
from unittest.mock import Mock, patch

from PIL import Image

from assets import download_urls
from check import GITHUB, ROOT, select_release, verify_site
from pages import DEMOS, SITE, check_page, frame_count

TAG = "v3.0.0-beta.2"
BASE = GITHUB + "raw/abc123/"
LINKS = "".join(f'<a href="{url}"></a>' for url in download_urls(TAG))
IMAGES = "".join(f'<img src="docs/images/{name}">' for name in DEMOS.values())


class ReleaseTests(unittest.TestCase):
    def test_push_includes_prereleases_and_excludes_drafts(self):
        releases = [
            dict(published_at="2026-01-03", tag_name="v4", draft=True),
            dict(published_at="2026-01-01", tag_name="v2", draft=False),
            dict(published_at="2026-01-02", tag_name=TAG, draft=False, prerelease=True),
        ]
        self.assertEqual(select_release("", lambda _: releases)["tag_name"], TAG)

    def test_publication_selects_exact_tag(self):
        get = Mock(return_value=dict(tag_name=TAG, draft=False))
        select_release(TAG, get)
        get.assert_called_once_with(f"releases/tags/{TAG}")
        with self.assertRaises(ValueError):
            select_release("v9", get)


class PageTests(unittest.TestCase):
    @patch("check.time.sleep")
    @patch("check.fetch")
    @patch("check.verify_page")
    def test_wait_for_new_viewer_even_when_html_is_unchanged(self, verify, fetch, sleep):
        def asset(name):
            return (ROOT / "docs" / name).read_bytes()

        fetch.side_effect = [asset("index.html"), b"old viewer",
                             asset("index.html"), asset("site.js"), asset("site.css")]
        verify_site("", TAG, True)
        sleep.assert_called_once_with(10)
        verify.assert_called_once()
        self.assertIn("?check=", fetch.call_args.args[0])

    @patch("check.time.sleep")
    @patch("check.fetch", return_value=b"stale")
    def test_pages_cannot_stay_stale(self, fetch, sleep):
        with self.assertRaisesRegex(ValueError, "does not match"):
            verify_site("zh/", TAG, True)
        self.assertEqual(fetch.call_count, 6)

    def test_readme_and_pinned_release(self):
        raw = "https://raw.githubusercontent.com/liuguowei4/pg-guard/123456/"
        for prefix, doc in [("", BASE), (raw, GITHUB + "releases/tag/" + TAG)]:
            markup = LINKS + IMAGES.replace("docs/", prefix + "docs/")
            self.assertEqual(check_page(markup, doc, TAG),
                             [(prefix or BASE) + "docs/images/" + name for name in DEMOS.values()])

    def test_no_missing_duplicate_external_or_stale_links(self):
        for markup in [IMAGES, LINKS, LINKS + IMAGES.replace("sql-guard", "draft-diff"),
                       LINKS + IMAGES.replace("docs/", "https://example.com/docs/"),
                       LINKS.replace(TAG, "v1") + IMAGES, LINKS + LINKS + IMAGES]:
            with self.subTest(markup=markup), self.assertRaises(ValueError):
                check_page(markup, BASE, TAG)

    def test_both_site_languages_use_matching_tabs_and_fallbacks(self):
        for path in ("", "zh/"):
            markup = (ROOT / "docs" / path / "index.html").read_text("utf-8")
            tag = markup.split("/releases/download/")[1].split("/")[0]
            self.assertEqual(len(check_page(markup, SITE + path, tag, website=True)), 4)
            for bad in [markup.replace('id="demo-guard"', 'id="demo-draft"'),
                        markup.replace("schema-explorer.gif", "wrong.gif", 1),
                        markup.replace(".zip.sha256", ".zip", 1)]:
                with self.assertRaises(ValueError):
                    check_page(bad, SITE + path, tag, website=True)

    def test_static_and_truncated_gifs_fail(self):
        data = BytesIO()
        first = Image.new("RGB", (2, 2), "white")
        first.save(data, "GIF")
        with self.assertRaisesRegex(ValueError, "Static"):
            frame_count(data.getvalue())
        data = BytesIO()
        first.save(data, "GIF", save_all=True, append_images=[Image.new("RGB", (2, 2), "red")])
        self.assertEqual(frame_count(data.getvalue()), 2)
        with self.assertRaises(ValueError):
            frame_count(data.getvalue()[:-1])
