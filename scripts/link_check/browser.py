"""Smoke-test the deployed demo viewer in headless Chrome on the CI runner."""

import re

from playwright.sync_api import expect, sync_playwright

from pages import DEMOS, SITE


def check_demos(page, path):
    url = SITE + path + "#demos"
    page.goto(url, wait_until="domcontentloaded")
    for key, filename in DEMOS.items():
        tab = page.locator(f"#tab-{key}")
        tab.click(timeout=10000)
        expect(tab).to_have_attribute("aria-selected", "true")
        expect(page.locator(f"#panel-{key}")).to_be_visible()
        image = page.locator(f"#demo-{key}")
        expect(image).to_be_visible()
        expect(image).to_have_attribute("src", re.compile(r".*/" + re.escape(filename) + "$"))
        # The old screenshot may still be visible while the GIF is downloading.
        page.wait_for_function(
            """url => {
                const img = document.querySelector('figure img:not([hidden])');
                return img && img.currentSrc === url && img.complete && img.naturalWidth > 0;
            }""",
            arg=SITE + "images/" + filename, timeout=15000,
        )
        print(f"{url} — {key} loaded {filename}", flush=True)


if __name__ == "__main__":
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel="chrome")
        page = browser.new_page(reduced_motion="no-preference")
        for path in ("", "zh/"):
            check_demos(page, path)
        browser.close()
