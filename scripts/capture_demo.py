"""Drive the actual local operator console and capture the six demo scenes."""
import argparse
import json
import os
import pathlib
import shutil
import time

from playwright.sync_api import sync_playwright

from smoke import ROOT, Pipeline, environment

cli = argparse.ArgumentParser()
cli.add_argument("--url", default="http://127.0.0.1:8080")
cli.add_argument("--output", type=pathlib.Path, default=ROOT / "output" / "screenshots")
cli.add_argument("--browser", default=os.environ.get("ULPF_CHROME"))
cli.add_argument("--credentials-root", type=pathlib.Path, default=ROOT)
args = cli.parse_args()
args.output.mkdir(parents=True, exist_ok=True)
chrome = args.browser
if not chrome and os.name == "nt":
    candidates = [
        pathlib.Path("C:/Program Files/Google/Chrome/Application/chrome.exe"),
        pathlib.Path("C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe"),
    ]
    chrome = next((str(candidate) for candidate in candidates if candidate.is_file()), None)
config = environment(args.credentials_root)
api = Pipeline(args.url, config)
api.wait(lambda: api.events(source="edge-waf")["total"] > 0)
auth = config["ULPF_ADMIN_TOKEN"]
shots = []
external = set()

with sync_playwright() as playwright:
    browser = playwright.chromium.launch(executable_path=chrome, headless=True, args=["--disable-background-networking"])
    context = browser.new_context(viewport={"width": 1440, "height": 900}, device_scale_factor=1,
                                  accept_downloads=True)
    def route_only_local(route):
        if route.request.url.startswith(args.url + "/"):
            route.continue_()
        else:
            external.add(route.request.url)
            route.abort()
    context.route("**/*", route_only_local)
    page = context.new_page()

    def shot(name):
        filename = args.output / (name + ".png")
        page.screenshot(path=str(filename), animations="disabled")
        shots.append(name)

    page.goto(args.url, wait_until="networkidle")
    page.get_by_label("Workspace token").fill(auth)
    page.get_by_role("button", name="Connect", exact=True).click()
    page.get_by_role("heading", name="Pipeline overview").wait_for()
    page.get_by_text("Cisco ASA edge", exact=True).wait_for()
    shot("01-overview")

    page.get_by_role("button", name="Event explorer", exact=True).click()
    page.get_by_label("Endpoint IP").fill("192.0.2.24")
    page.get_by_label("Disposition").select_option("blocked")
    page.get_by_role("button", name="Apply", exact=True).click()
    page.get_by_role("button", name="Inspect event ", exact=False).first.wait_for()
    page.wait_for_timeout(350)
    shot("02-cross-vendor")
    page.get_by_role("button", name="Inspect event ", exact=False).first.click()
    page.get_by_role("dialog", name="Event detail").get_by_text("Original SHA-256").wait_for()
    shot("03-lineage")
    page.get_by_role("button", name="Original bytes", exact=True).click()
    page.locator(".drawer pre").wait_for()
    with page.expect_download() as evidence:
        page.get_by_role("button", name="Signed evidence").click()
    evidence.value.save_as(str(args.output / "demo-evidence.json"))
    shot("04-original")
    page.get_by_role("button", name="Close event").click()

    page.get_by_role("button", name="Parser workbench").click()
    page.get_by_role("button", name="Load WAF example").click()
    page.get_by_role("button", name="Validate", exact=True).click()
    page.get_by_text("Pack validation complete.").wait_for()
    shot("05-parser")
    page.get_by_role("button", name="Save candidate").click()
    page.get_by_role("button", name="Compare on archive").click()
    page.get_by_role("button", name="Start replay").click()
    page.get_by_role("heading", name="Compare an event").wait_for(timeout=90000)
    comparison_panel = page.locator(".compare-panel")
    comparison_panel.scroll_into_view_if_needed()
    page.wait_for_timeout(250)
    shot("06-replay")
    page.get_by_label("Dataset name").fill("waf-reviewed-" + str(int(time.time())))
    published_name = page.get_by_label("Dataset name").input_value()
    page.get_by_role("button", name="Publish reviewed dataset").click()
    page.get_by_text("Published as " + published_name).wait_for()
    page.get_by_role("button", name="Datasets", exact=True).click()
    page.get_by_role("combobox", name="Dataset").select_option(published_name)
    page.get_by_role("button", name="Download Parquet file").first.wait_for()
    page.wait_for_timeout(300)
    with page.expect_download() as ocsf:
        page.get_by_role("button", name="OCSF NDJSON").click()
    ocsf.value.save_as(str(args.output / "reviewed-ocsf.ndjson"))
    shot("07-dataset")

    page.set_viewport_size({"width": 428, "height": 900})
    page.get_by_role("button", name="Overview", exact=True).click()
    page.get_by_role("heading", name="Pipeline overview").wait_for()
    assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
    shot("08-mobile")
    browser.close()
assert not external, sorted(external)
docs = ROOT / "docs" / "images"
docs.mkdir(parents=True, exist_ok=True)
shutil.copy2(args.output / "01-overview.png", docs / "console.png")
print(json.dumps({"shots":shots,"third_party_requests":len(external),"published":published_name},indent=2))
