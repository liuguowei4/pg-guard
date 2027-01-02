import unittest
from io import BytesIO
from unittest.mock import Mock, patch

from PIL import Image, ImageSequence

from assets import download_urls
from check import GITHUB, ROOT, select_release, verify_release_notes, verify_site
from pages import DEMOS, SITE, Page, check_page, frame_count


def download_links(tag):
    return "".join(f'<a href="{url}"></a>' for url in download_urls(tag))


TAG = "v3.0.0-beta.2"
RELEASE_COUNTS = {
    "v0.3.0": {6, 9, 13},
    "v0.4.0": {6, 9, 13},
    "v0.5.0": {9, 13},
    TAG: {13},
}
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
    def test_site_posters_and_playback_times_match_the_recordings(self):
        durations = {}
        for filename in DEMOS.values():
            with Image.open(ROOT / "docs/images" / filename) as gif:
                durations[filename] = sum(frame.info["duration"] for frame in ImageSequence.Iterator(gif))
        for lang in ("", "zh"):
            base = ROOT / "docs" / lang
            page = Page((base / "index.html").read_text("utf-8"))
            for img in page.images:
                if "data-gif" not in img:
                    continue
                with self.subTest(lang=lang, demo=img["id"]):
                    filename = (base / img["data-gif"]).name
                    self.assertAlmostEqual(int(img["data-duration"]), durations[filename] / 1000, delta=0.5)
                    with Image.open(base / img["src"]) as poster:
                        # Some originals are larger than the player. Avoid upscaling.
                        self.assertGreaterEqual(poster.width, int(img["width"]))
                        self.assertGreaterEqual(poster.height, int(img["height"]))
                        self.assertFalse(getattr(poster, "is_animated", False))
                        poster.verify()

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

    def test_readme_resolves_all_thirteen_gifs(self):
        urls = check_page(LINKS + IMAGES, BASE, TAG)
        self.assertEqual(len(urls), 13)
        self.assertEqual(urls, [BASE + "docs/images/" + name for name in DEMOS.values()])

    @patch("check.fetch")
    @patch("check.inspect_gif")
    def test_only_earlier_release_notes_can_pin_complete_prior_sets(self, inspect, fetch):
        raw = "https://raw.githubusercontent.com/liuguowei4/pg-guard/"
        original = [raw + "abc123/docs/images/" + name + ".gif" for name in
                    ("sql-guard", "draft-diff", "schema-explorer", "column-completion",
                     "impact-estimate", "transaction-rollback")]
        added = [raw + "def456/docs/images/" + name + ".gif" for name in
                 ("prod-unlock", "row-thresholds", "prod-review")]
        current = [raw + "ghi789/docs/images/" + name + ".gif" for name in
                   ("session-monitor", "lock-chain", "transaction-risk", "impact-comparison")]
        recordings = original + added + current
        for tag, allowed in RELEASE_COUNTS.items():
            for count in range(len(original), len(recordings) + 1):
                urls = recordings[:count]
                notes = download_links(tag) + "".join(f'<img src="{url}">' for url in urls)
                fetch.return_value = notes.encode()
                inspect.reset_mock()
                fetch.reset_mock()
                with self.subTest(tag=tag, count=count):
                    if count in allowed:
                        self.assertIn(f"{len(urls)} animated GIFs", verify_release_notes(tag))
                        self.assertEqual([call.args[0] for call in inspect.call_args_list], urls)
                    else:
                        with self.assertRaises(ValueError):
                            verify_release_notes(tag)
                        inspect.assert_not_called()
                    fetch.assert_called_once_with(GITHUB + "releases/tag/" + tag)
                    if count < len(recordings):
                        with self.assertRaises(ValueError):
                            check_page(notes, BASE, tag)

    @patch("check.fetch")
    @patch("check.inspect_gif")
    def test_release_rejects_incomplete_demos_and_wrong_downloads(self, inspect, fetch):
        raw = "https://raw.githubusercontent.com/liuguowei4/pg-guard/abc123/docs/images/"
        images = {name: f'<img src="{raw}{name}">' for name in DEMOS.values()}
        for tag, counts in RELEASE_COUNTS.items():
            notes = download_links(tag) + "".join(images.values())
            for count in counts:
                subset = download_links(tag) + "".join(list(images.values())[:count])
                for replacement in ("", images["session-monitor.gif"], images["impact-estimate.gif"]):
                    fetch.return_value = subset.replace(images["transaction-rollback.gif"], replacement).encode()
                    with self.subTest(tag=tag, count=count, replacement=replacement), self.assertRaisesRegex(
                            ValueError, "transaction-rollback"):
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
            self.assertEqual(len(check_page(markup, SITE + path, tag, website=True)), 13)
            for bad in [markup.replace('id="demo-guard"', 'id="demo-draft"'),
                        markup.replace("schema-explorer.gif", "wrong.gif", 1),
                        markup.replace('id="demo-impact"', 'id="demo-rollback"'),
                        markup.replace("transaction-rollback.gif", "impact-estimate.gif", 1),
                        markup.replace('id="demo-unlock"', 'id="demo-review"'),
                        markup.replace("row-thresholds.gif", "prod-review.gif", 1),
                        markup.replace('id="demo-sessions"', 'id="demo-locks"'),
                        markup.replace("transaction-risk.gif", "impact-comparison.gif", 1),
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
