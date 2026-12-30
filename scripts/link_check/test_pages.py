import unittest
from io import BytesIO
from unittest.mock import Mock, patch

from PIL import Image

from assets import download_urls
from check import GITHUB, ROOT, select_release, verify_release_notes, verify_site
from pages import DEMOS, SITE, check_page, frame_count


def download_links(tag):
    return "".join(f'<a href="{url}"></a>' for url in download_urls(tag))


TAG = "v3.0.0-beta.2"
BASE = GITHUB + "raw/abc123/"
LINKS = download_links(TAG)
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

    def test_readme_resolves_all_six_gifs(self):
        urls = check_page(LINKS + IMAGES, BASE, TAG)
        self.assertEqual(len(urls), 6)
        self.assertEqual(urls, [BASE + "docs/images/" + name for name in DEMOS.values()])

    @patch("check.fetch")
    @patch("check.inspect_gif")
    def test_release_can_pin_six_recordings_to_different_commits(self, inspect, fetch):
        raw = "https://raw.githubusercontent.com/liuguowei4/pg-guard/"
        urls = [raw + "abc123/docs/images/" + name + ".gif" for name in
                ("sql-guard", "draft-diff", "schema-explorer", "column-completion")]
        urls += [raw + "def456/docs/images/" + name + ".gif" for name in
                 ("impact-estimate", "transaction-rollback")]
        notes = LINKS + "".join(f'<img src="{url}">' for url in urls)
        fetch.return_value = notes.encode()
        summary = verify_release_notes(TAG)
        fetch.assert_called_once_with(GITHUB + "releases/tag/" + TAG)
        self.assertIn("6 animated GIFs", summary)
        self.assertEqual([call.args[0] for call in inspect.call_args_list], urls)

    @patch("check.fetch")
    @patch("check.inspect_gif")
    def test_release_rejects_incomplete_demos_and_wrong_downloads(self, inspect, fetch):
        raw = "https://raw.githubusercontent.com/liuguowei4/pg-guard/abc123/docs/images/"
        images = {name: f'<img src="{raw}{name}">' for name in DEMOS.values()}
        for tag in ("v0.3.0", TAG):
            notes = download_links(tag) + "".join(images.values())
            old = notes.replace(images["impact-estimate.gif"], "")
            fetch.return_value = old.replace(images["transaction-rollback.gif"], "").encode()
            with self.subTest(tag=tag, case="only four"), self.assertRaisesRegex(
                    ValueError, "impact-estimate.*transaction-rollback"):
                verify_release_notes(tag)
            for name, image in images.items():
                for bad in (notes.replace(image, ""), notes + image):
                    fetch.return_value = bad.encode()
                    with self.subTest(tag=tag, name=name), self.assertRaisesRegex(ValueError, name):
                        verify_release_notes(tag)
            for bad in (notes.replace("transaction-rollback", "impact-estimate"),
                        notes.replace(raw, "https://example.com/", 1),
                        notes.replace(tag, "v0.1.0", 1), notes.replace(".zip.sha256", ".zip")):
                fetch.return_value = bad.encode()
                with self.subTest(tag=tag, markup=bad), self.assertRaises(ValueError):
                    verify_release_notes(tag)
        inspect.assert_not_called()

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
            self.assertEqual(len(check_page(markup, SITE + path, tag, website=True)), 6)
            for bad in [markup.replace('id="demo-guard"', 'id="demo-draft"'),
                        markup.replace("schema-explorer.gif", "wrong.gif", 1),
                        markup.replace('id="demo-impact"', 'id="demo-rollback"'),
                        markup.replace("transaction-rollback.gif", "impact-estimate.gif", 1),
                        markup + '<img id="demo-impact" data-gif="/pg-guard/images/impact-estimate.gif">',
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
