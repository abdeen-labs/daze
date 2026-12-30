"""Renders every mockup to design/directions. Run with ~/.venvs/tools/bin/python."""
import pathlib, sys
from playwright.sync_api import sync_playwright

here = pathlib.Path(__file__).resolve().parent
wanted = sys.argv[1:] or ["solid", "lanes", "panel", "mix"]
with sync_playwright() as p:
    browser = p.chromium.launch(channel="chrome")
    page = browser.new_page(viewport={"width": 1480, "height": 1000}, device_scale_factor=2)
    page.on("console", lambda m: print("console:", m.text))
    page.on("pageerror", lambda e: print("error:", e))
    for name in wanted:
        page.goto((here / f"{name}.html").as_uri(), wait_until="networkidle")
        page.evaluate("document.fonts.ready")
        print(name, page.evaluate("[...document.fonts].filter(f=>f.status=='loaded').map(f=>f.family+f.weight).join()"))
        for el in page.query_selector_all(".stage"):
            el.screenshot(path=here.parent / f"{name}-{el.get_attribute('id')}.png")
    browser.close()
