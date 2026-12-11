"""Render a 115-second walkthrough from verified console screenshots."""
import argparse
import json
import pathlib
import shutil
import subprocess
import textwrap

import imageio_ffmpeg
from PIL import Image, ImageDraw, ImageFont

parser = argparse.ArgumentParser()
parser.add_argument("--benchmark", type=pathlib.Path, required=True)
parser.add_argument("--output", type=pathlib.Path, default=pathlib.Path("output/demo.mp4"))
parser.add_argument("--screenshots", type=pathlib.Path, default=pathlib.Path("output/screenshots"))
parser.add_argument("--narration", type=pathlib.Path, help="Folder containing optional WAV files named 01.wav through 06.wav")
cli = parser.parse_args()
report = json.loads(cli.benchmark.read_text(encoding="utf-8"))
screenshots = cli.screenshots
proof = json.loads((screenshots / "capture.json").read_text(encoding="utf-8"))
staging = pathlib.Path(".local/demo")
staging.mkdir(parents=True, exist_ok=True)
cli.output.parent.mkdir(parents=True, exist_ok=True)
ffmpeg = imageio_ffmpeg.get_ffmpeg_exe()

navy = "#20363c"
background = "#f7f5ef"
line = "#cecfc3"
ink = "#222e31"
sage = "#31594c"
copper = "#9a5631"
muted = "#546262"
font_dir = pathlib.Path("C:/Windows/Fonts")


def font(size, bold=False, serif=False):
    options = [font_dir / ("georgia.ttf" if serif else "arialbd.ttf" if bold else "arial.ttf"),
               pathlib.Path("/usr/share/fonts/truetype/dejavu") / ("DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf")]
    for path in options:
        if path.exists():
            return ImageFont.truetype(str(path), size=size)
    return ImageFont.load_default(size=size)


def text(draw, x, y, label, size, color, bold=False, serif=False):
    draw.text((x, y), label, font=font(size, bold, serif), fill=color)


def wrap(draw, x, y, copy, chars, size, color):
    for index, row in enumerate(textwrap.wrap(copy, chars)):
        text(draw, x, y + index * (size + 11), row, size, color)


def stage(title, detail, screenshot=None, kind="screen"):
    frame = Image.new("RGB", (1920, 1080), background)
    draw = ImageDraw.Draw(frame)
    draw.rectangle((0, 0, 1920, 80), fill=navy)
    text(draw, 58, 24, "Log Pipeline", 31, background, serif=True)
    text(draw, 1546, 28, "SIH 2026   /   PS 26156", 23, background)
    if kind == "opening":
        draw.line((62, 228, 684, 228), fill=copper, width=3)
        text(draw, 61, 288, "Replayable", 100, ink, serif=True)
        text(draw, 61, 410, "Log Pipeline", 100, ink, serif=True)
        wrap(draw, 64, 584, "Trace a live routing update from its original bytes to a reviewed dataset.", 31, 36, muted)
        image = Image.open(screenshots / screenshot).convert("RGB")
        image = image.resize((1100, round(image.height * 1100 / image.width)), Image.Resampling.LANCZOS)
        frame.paste(image, (758, 282))
    elif kind == "benchmark":
        text(draw, 75, 152, title, 58, ink, serif=True)
        metrics = [
            (f"{report['eventsPerSecond']:,.0f}/s", "Broker admissions"),
            (f"{report['latencyMs']['p95']/1000:.2f} s", "p95 search visibility"),
            (f"{report['archiveDelta']:,}", "Captures reconciled"),
        ]
        for index, (value, caption) in enumerate(metrics):
            x = 75 + index * 605
            draw.line((x, 318, x + 531, 318), fill=line, width=2)
            text(draw, x, 357, value, 78, sage, serif=True)
            text(draw, x, 473, caption, 33, ink)
        wrap(draw, 75, 653, detail, 90, 34, muted)
    elif kind == "closing":
        text(draw, 75, 222, title, 73, ink, serif=True)
        text(draw, 75, 393, "github.com/charan22-eng/replayable-log-pipeline", 47, sage)
        wrap(draw, 76, 561, detail, 63, 39, muted)
    else:
        text(draw, 61, 113, title, 51, ink, serif=True)
        image = Image.open(screenshots / screenshot).convert("RGB")
        image.thumbnail((1248, 780), Image.Resampling.LANCZOS)
        x, y = 60, 196
        draw.rectangle((x-2, y-2, x+image.width+2, y+image.height+2), outline=line, width=2)
        frame.paste(image, (x, y))
        start = x + image.width + 48
        draw.line((start, 249, 1831, 249), fill=copper, width=3)
        wrap(draw, start, 288, detail, 27, 34, ink)
    draw.line((60, 1006, 1860, 1006), fill=line, width=2)
    text(draw, 61, 1027, "Evaluation walkthrough   /   v0.2.0", 21, muted)
    return frame


cards = [
    (13, "Replayable Log Pipeline", "", "cover-detail.png", "opening"),
    (7, "Start in the source register", "Select RIPE RIS Live from the registered feeds.", "02-overview.png", "screen"),
    (8, "Watch new captures arrive", "Follow live refreshes the query every four seconds.", None, "motion"),
    (6, "Open a routing update", "Inspect the peer, AS path and advertised prefixes.", "04-routing-update.png", "screen"),
    (8, "Follow a mapped field", "The peer IP maps to the source endpoint in OCSF.", "05-field-lineage.png", "screen"),
    (12, "Verify the original evidence", "Retrieve the archived JSON and its signed SHA-256 manifest.", "06-original-bytes.png", "screen"),
    (12, "Compare parser releases", "Both releases read the same minute of archived RIPE events.", "07-replay.png", "screen"),
    (18, f"Recover {proof['recovered']} quarantined updates", "The candidate normalizes the same captures and preserves their raw evidence.", "replay-detail.png", "screen"),
    (11, "Export the reviewed dataset", f"{proof['exported']} events are available as OCSF NDJSON and committed Parquet.", "08-export.png", "screen"),
    (10, "Recorded single-host benchmark", "v0.1.0 synthetic workload. Fifteen minutes at 2,000 offered events per second with four workers.", None, "benchmark"),
    (10, "Run v0.2.0", "Get the source, the presentation, and the signed offline bundle from the GitHub release.", None, "closing"),
]
assert sum(row[0] for row in cards) == 115
visuals = []
for index, (length, title, detail, screenshot, kind) in enumerate(cards):
    out = staging / f"clip-{index:02d}.mp4"
    if kind == "motion":
        live_frames = sorted((screenshots / "motion").glob("live-*.png"))
        assert len(live_frames) == length * 2
        for frame_index, path in enumerate(live_frames):
            stage(title, detail, path.relative_to(screenshots)).save(staging / f"motion-{frame_index:02d}.png")
        input_args = ["-framerate", "2", "-i", str(staging / "motion-%02d.png")]
    else:
        still = staging / f"frame-{index:02d}.png"
        stage(title, detail, screenshot, kind).save(still)
        input_args = ["-loop", "1", "-framerate", "24", "-i", str(still)]
    subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", *input_args,
                    "-t", str(length), "-vf", "fps=24", "-c:v", "libx264", "-threads", "2",
                    "-pix_fmt", "yuv420p", "-preset", "veryfast", "-crf", "20", str(out)], check=True)
    visuals.append(out)
sequence = staging / "visuals.txt"
sequence.write_text("".join(f"file '{video.name}'\n" for video in visuals), encoding="utf-8")
silent = staging / "visuals.mp4"
subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0",
                "-i", str(sequence), "-c", "copy", str(silent)], check=True)
if cli.narration:
    pieces = []
    for index, duration in enumerate([13, 21, 20, 30, 21, 10], 1):
        source = cli.narration / f"{index:02d}.wav"
        piece = staging / f"audio-{index:02d}.wav"
        subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-i", str(source),
                        "-af", "apad,loudnorm", "-t", str(duration), "-ar", "44100", "-ac", "1", str(piece)], check=True)
        pieces.append(piece)
    audio_list = staging / "audio.txt"
    audio_list.write_text("".join(f"file '{piece.name}'\n" for piece in pieces), encoding="utf-8")
    subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-i", str(silent),
                    "-f", "concat", "-safe", "0", "-i", str(audio_list), "-c:v", "copy", "-c:a", "aac",
                    "-b:a", "128k", "-movflags", "+faststart", "-t", "115", str(cli.output)], check=True)
else:
    shutil.copy2(silent, cli.output)
print(json.dumps({"video": str(cli.output), "seconds": 115, "scenes": len(cards), "narration": bool(cli.narration)}, indent=2))
