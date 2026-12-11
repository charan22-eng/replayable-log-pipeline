"""Capture a release walkthrough of an active RIPE connection and published replay."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import time

from PIL import Image
from playwright.sync_api import sync_playwright

from smoke import Pipeline, ROOT, environment


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--credentials-root", type=Path, default=ROOT)
parser.add_argument("--output", type=Path, required=True)
parser.add_argument("--dataset", default="ripe-demo-review")
parser.add_argument("--browser", default=os.environ.get("ULPF_CHROME"))
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)
motion = args.output / "motion"
motion.mkdir(exist_ok=True)
credentials = environment(args.credentials_root)
url = "http://127.0.0.1:8080"
api = Pipeline(url, credentials)
replay = next(row for row in api.request("/api/v1/replays") if row["published_name"] == args.dataset)
review = api.request(f"/api/v1/replays/{replay['id']}")["comparison"]
assert review["recovered"] > 0

if not args.browser and os.name == "nt":
    args.browser = next((str(exe) for exe in (
        Path("C:/Program Files/Google/Chrome/Application/chrome.exe"),
        Path("C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe"),
    ) if exe.exists()), None)

with sync_playwright() as playwright, playwright.chromium.launch(executable_path=args.browser) as browser:
    context = browser.new_context(viewport={"width": 1440, "height": 900}, accept_downloads=True)
    external = []

    def route_local(route):
        if route.request.url.startswith(url + "/"):
            route.continue_()
            return
        external.append(route.request.url)
        route.abort()

    context.route("**/*", route_local)
    page = context.new_page()

    def shot(name):
        page.screenshot(path=str(args.output / f"{name}.png"), animations="disabled")

    page.goto(url, wait_until="networkidle")
    page.evaluate("document.fonts.ready")
    page.get_by_role("button", name="Map fields", exact=True).click()
    shot("01-sign-in")
    page.get_by_label("Workspace token").fill(credentials["ULPF_ADMIN_TOKEN"])
    page.get_by_role("button", name="Connect", exact=True).click()
    page.get_by_role("button", name="RIPE RIS Live", exact=True).wait_for()
    shot("02-overview")

    page.get_by_role("button", name="RIPE RIS Live", exact=True).click()
    count = page.get_by_text("events in this query", exact=False)
    count.wait_for()
    assert page.get_by_role("button", name="Follow live").get_attribute("aria-pressed") == "true"
    before = count.inner_text()
    began = time.monotonic()
    for index in range(16):
        page.wait_for_timeout(max(0, (began + index * 0.5 - time.monotonic()) * 1000))
        page.screenshot(path=str(motion / f"live-{index:02}.png"), animations="disabled")
    if count.inner_text() == before:
        raise RuntimeError("The RIPE query did not refresh during capture. Check the live bridge.")
    after = count.inner_text()
    shot("03-live-events")

    inspect = page.get_by_role("button", name="Inspect event").first
    capture = inspect.get_attribute("aria-label").removeprefix("Inspect event ")
    inspect.click()
    detail = page.get_by_role("dialog", name="Event detail")
    detail.get_by_text("rrc00.ripe.net", exact=True).wait_for()
    shot("04-routing-update")
    detail.get_by_role("button", name="Field lineage").click()
    detail.get_by_text("data.peer", exact=True).wait_for()
    shot("05-field-lineage")
    detail.get_by_role("button", name="Original bytes").click()
    raw = api.original(capture)
    assert json.loads(detail.locator("pre").inner_text()) == json.loads(raw)
    with page.expect_download() as evidence:
        detail.get_by_role("button", name="Signed evidence").click()
    signed = json.loads(evidence.value.path().read_text(encoding="utf-8"))
    assert signed["manifest"]["sha256"] == hashlib.sha256(raw).hexdigest()
    shot("06-original-bytes")
    detail.get_by_role("button", name="Close event").click()

    page.get_by_role("button", name="Replay runs", exact=True).click()
    page.get_by_role("row").filter(has_text=args.dataset).get_by_role("button", name="Review replay run").click()
    page.locator(".compare-panel").get_by_text("normalized", exact=True).wait_for()
    page.locator(".replay-metrics").scroll_into_view_if_needed()
    shot("07-replay")
    page.get_by_role("button", name="Datasets", exact=True).click()
    page.get_by_role("combobox", name="Dataset").select_option(args.dataset)
    page.get_by_role("button", name="Download Parquet file").first.wait_for()
    with page.expect_download() as exported:
        page.get_by_role("button", name="OCSF NDJSON", exact=True).click()
    rows = exported.value.path().read_text(encoding="utf-8").splitlines()
    assert len(rows) == review["events"]
    shot("08-export")

    page.set_viewport_size({"width": 390, "height": 900})
    page.get_by_role("button", name="Overview", exact=True).click()
    page.get_by_role("heading", name="Pipeline overview").wait_for()
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    shot("09-mobile")
    assert not external, external

for source, detail, box in (
    ("01-sign-in", "cover-detail", (202, 395, 843, 691)),
    ("04-routing-update", "routing-detail", (680, 0, 1440, 515)),
    ("07-replay", "replay-detail", (72, 384, 1368, 900)),
):
    with Image.open(args.output / f"{source}.png") as image:
        image.crop(box).save(args.output / f"{detail}.png")

proof = {"live_before": before, "live_after": after, "recovered": review["recovered"],
         "exported": len(rows), "dataset": args.dataset, "evidence_hash_matches": True,
         "third_party_browser_requests": len(external)}
(args.output / "capture.json").write_text(json.dumps(proof, indent=2) + "\n", encoding="utf-8")
print(json.dumps(proof))
