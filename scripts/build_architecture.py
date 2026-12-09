"""Create the two-page SIH architecture handout from measured pipeline results."""
import argparse
import json
import pathlib

from reportlab.lib import colors
from reportlab.lib.enums import TA_LEFT
from reportlab.lib.styles import ParagraphStyle
from reportlab.lib.utils import ImageReader
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen import canvas
from reportlab.platypus import Paragraph

parser = argparse.ArgumentParser()
parser.add_argument("--benchmark", type=pathlib.Path, required=True)
parser.add_argument("--output", type=pathlib.Path, default=pathlib.Path("output/architecture.pdf"))
options = parser.parse_args()
benchmark = json.loads(options.benchmark.read_text(encoding="utf-8"))
options.output.parent.mkdir(parents=True, exist_ok=True)
font_path = pathlib.Path("C:/Windows/Fonts")
if (font_path / "arial.ttf").is_file():
    pdfmetrics.registerFont(TTFont("ULPF", str(font_path / "arial.ttf")))
    pdfmetrics.registerFont(TTFont("ULPF-Bold", str(font_path / "arialbd.ttf")))
    NORMAL, BOLD = "ULPF", "ULPF-Bold"
else:
    NORMAL, BOLD = "Helvetica", "Helvetica-Bold"
width, height = 612, 792
margin = 42
navy = "#142332"
ink = "#17283A"
muted = "#435A6C"
teal = "#087667"
teal_clear = "#DEF1EA"
rail = "#D6E1E8"
soft = "#F3F7FA"
doc = canvas.Canvas(str(options.output), pagesize=(width, height), pageCompression=1)
doc.setTitle("Replayable Log Pipeline | SIH 2026")
doc.setSubject("Universal Log Pre-processing Framework architecture")


def rect(x, y, w, h, fill, stroke=None, radius=0):
    doc.setFillColor(colors.HexColor(fill))
    if stroke:
        doc.setStrokeColor(colors.HexColor(stroke))
    doc.roundRect(x, y, w, h, radius, fill=1, stroke=bool(stroke))


def label(x, y, value, font=NORMAL, size=11, color=ink):
    doc.setFont(font, size)
    doc.setFillColor(colors.HexColor(color))
    doc.drawString(x, y, value)


def block(x, top, w, content, size=10.5, leading=15, color=muted, font=NORMAL):
    style = ParagraphStyle("ULPF paragraph", fontName=font, fontSize=size, leading=leading,
                           textColor=colors.HexColor(color), alignment=TA_LEFT)
    paragraph = Paragraph(content, style)
    _, h = paragraph.wrap(w, 800)
    paragraph.drawOn(doc, x, top - h)
    return top - h


def header(title, subtitle, page):
    rect(0, 682, width, 110, navy)
    label(margin, 754, "SIH 2026   /   PS 26156", BOLD, 9, "#86DCCA")
    label(margin, 715, title, BOLD, 31, "#FFFFFF")
    label(margin, 693, subtitle, NORMAL, 11, "#B8CFDD")
    doc.setStrokeColor(colors.HexColor(rail))
    doc.line(margin, 37, width - margin, 37)
    label(margin, 22, "NTRO problem brief  /  Universal Log Pre-processing Framework", NORMAL, 8, muted)
    label(width - 59, 22, str(page) + "/2", BOLD, 8, teal)


def item(x, top, w, title, details):
    label(x, top, title, BOLD, 12.5)
    return block(x, top - 8, w, details)


header("Replayable Log Pipeline", "System architecture and data contracts", 1)
block(margin, 660, 525, "Perimeter devices emit incompatible records. The framework archives each admitted payload and projects supported events into OCSF 1.9.0. Unknown formats stay available for later decoding.", 11, 15.5)
label(margin, 605, "Capture and normalization", BOLD, 15)
stages = [("Collectors", "Syslog, HTTP, files"), ("Kafka", "Capture receipt"), ("Raw archive", "Verified SHA-256"),
          ("Projection", "Pinned release"), ("Outputs", "Search and Parquet")]
for index, (title, desc) in enumerate(stages):
    x = margin + index * 107
    rect(x, 528, 99, 55, teal_clear if index in (2, 3) else soft, rail, 7)
    label(x + 8, 560, title, BOLD, 10, teal if index in (2, 3) else ink)
    label(x + 8, 543, desc, NORMAL, 8, muted)
    if index < len(stages)-1:
        doc.setStrokeColor(colors.HexColor(teal))
        doc.line(x + 99, 555, x + 107, 555)
        doc.line(x + 105, 557, x + 107, 555)
        doc.line(x + 105, 553, x + 107, 555)
block(margin, 510, 525, "PostgreSQL commits the verified archive checkpoint and projection job together. Normalization workers claim batches independently. The API serves the React console and manages replay.", 10.5, 15)
item(margin, 453, 244, "Identity and provenance",
     "The capture ID combines stream UUID, partition and offset. Every result links to its original bytes and hash. Repeated input bytes can have distinct capture IDs.")
item(316, 453, 244, "Projection contract",
     "Each envelope records source, receive time, parser release and status. Valid output includes an OCSF event. Partial and quarantined records retain their diagnostics.")
item(margin, 368, 244, "Decoder coverage",
     "Syslog, JSON, XML, CSV, CEF, LEEF and proprietary text. Public layouts cover selected Cisco ASA, PAN-OS, FortiGate and Suricata events.")
item(316, 368, 244, "Onboarding",
     "YAML packs define the source matcher, typed transformations and target class. Fixture assertions catch coverage changes before activation.")
rect(margin, 107, 528, 167, navy, radius=9)
label(margin + 16, 248, "Historical correction with replay", BOLD, 14, "#90E5D3")
block(margin + 16, 235, 493,
      "1. Freeze the archive selection and choose a baseline and a candidate.<br/>"
      "2. Reprocess identical capture IDs and compare coverage and values.<br/>"
      "3. Publish reviewed results as a named dataset. Activate the pack separately for future batches.",
      10.5, 21, "#DFECF2")
block(margin + 16, 163, 493,
      "Investigators can export exact bytes in a signed evidence bundle. The verifier checks its Ed25519 signature and the original SHA-256.",
      10, 14, "#AAC8D4")
block(margin, 84, 525,
      'Standards used in the implementation include <link href="https://datatracker.ietf.org/doc/html/rfc5424" color="#087667">RFC 5424</link> and '
      '<link href="https://github.com/ocsf/ocsf-schema/releases/tag/1.9.0" color="#087667">OCSF 1.9.0</link>.',
      9, 13)
doc.showPage()

header("Deployment and verification", "Single-host measurements and capacity design", 2)
stored = benchmark["archiveDelta"]
latency = benchmark["latencyMs"]["p95"]
metrics = [
    (f"{benchmark['eventsPerSecond']:,.0f} /s", "Broker admissions"),
    (f"{latency / 1000:.2f} s" if latency is not None else "No sample", "p95 search visibility"),
    (f"{stored:,}", "Captures archived"),
]
for index, (value, caption) in enumerate(metrics):
    x = margin + index * 179
    rect(x, 589, 169, 68, soft, rail, 7)
    label(x + 11, 621, value, BOLD, 25, teal if index == 0 else ink)
    label(x + 11, 602, caption, NORMAL, 9, muted)
reconciliation = "Archive and search totals reconciled after drain." if benchmark["reconciled"] else "See the benchmark report for the remaining difference after drain."
block(margin, 576, 525,
      f"Measured for {benchmark['durationSeconds']} seconds at {benchmark['offeredRate']:,} offered events/s with "
      f"{benchmark['workers']} workers on one i5-13420H Windows host. Docker had approximately 7.6 GiB RAM. "
      f"{benchmark['latencyMs']['probes']} probes measured capture-to-search latency. {reconciliation}", 10, 14)
label(margin, 511, "Failure recovery and access", BOLD, 15)
item(margin, 482, 245, "Interrupted archive write",
     "The checkpoint advances only after verification. A restarted worker reuses the reserved offset range and verifies any existing object.")
item(316, 482, 244, "Independent sink delivery",
     "Search and lake progress are recorded separately. A failed delivery retries with the same dataset ID, capture IDs and projection.")
item(margin, 401, 245, "Evidence access",
     "Viewer, investigator, operator and administrator permissions restrict evidence reads, pack changes and replay publication.")
item(316, 401, 244, "Air-gapped operation",
     "Load digest-bound images from signed media. Start Compose with pulls and builds disabled. Local assets and schemas ship with the image.")
rect(margin, 176, 528, 130, teal_clear, rail, 8)
label(margin + 15, 280, "Multi-host sizing model", BOLD, 14, teal)
block(margin + 15, 267, 497,
      "3 billion events per day at 1 KiB each implies about 34,722 events/s on average, 104,167 events/s at a 3× peak, "
      "and 3.07 TB/day of raw input. Size storage with measured compression, replication and retention. "
      "A separate cluster run is required to validate that capacity.", 10.5, 15.5)
block(margin + 15, 206, 497, "Replicated Kafka feeds partitioned archivers. Shared object storage and PostgreSQL let normalization workers scale independently.", 9.5, 13, teal)
label(margin, 143, "Evaluation materials", BOLD, 13)
url = "https://github.com/charan22-eng/replayable-log-pipeline"
block(margin, 131, 525,
      f'<link href="{url}" color="#087667">{url}</link><br/>'
      "The tagged release contains the setup guide, runnable fixture corpus, demo, and benchmark results.", 10, 15)
doc.showPage()
doc.save()
