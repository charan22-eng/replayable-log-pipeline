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
parser.add_argument("--narration", type=pathlib.Path, help="Folder containing optional WAV files named 01.wav through 06.wav")
cli = parser.parse_args()
report = json.loads(cli.benchmark.read_text(encoding="utf-8"))
screenshots = pathlib.Path("output/screenshots")
staging = pathlib.Path(".local/demo")
staging.mkdir(parents=True, exist_ok=True)
cli.output.parent.mkdir(parents=True, exist_ok=True)
ffmpeg = imageio_ffmpeg.get_ffmpeg_exe()

navy = "#0d1721"
background = "#162534"
line = "#2a4050"
white = "#edf5fb"
mint = "#84e2d0"
muted = "#aec3d0"
font_dir = pathlib.Path("C:/Windows/Fonts")


def font(size, bold=False):
    options = [font_dir / ("arialbd.ttf" if bold else "arial.ttf"),
               pathlib.Path("/usr/share/fonts/truetype/dejavu") / ("DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf")]
    for path in options:
        if path.exists():
            return ImageFont.truetype(str(path), size=size)
    return ImageFont.load_default(size=size)


def text(draw, x, y, label, size, color, bold=False):
    draw.text((x, y), label, font=font(size, bold), fill=color)


def wrap(draw, x, y, copy, chars, size, color):
    for index, row in enumerate(textwrap.wrap(copy, chars)):
        text(draw, x, y + index * (size + 11), row, size, color)


def stage(title, detail, screenshot=None, kind="screen"):
    frame = Image.new("RGB", (1920, 1080), navy)
    draw = ImageDraw.Draw(frame)
    draw.rectangle((0, 0, 1920, 84), fill=background)
    text(draw, 57, 25, "REPLAYABLE LOG PIPELINE", 27, white, True)
    text(draw, 1480, 29, "SIH 2026 / PS 26156", 24, mint, True)
    if kind == "opening":
        draw.rectangle((70, 270, 250, 280), fill=mint)
        text(draw, 70, 326, "Replayable Log", 109, white, True)
        text(draw, 70, 447, "Pipeline", 109, white, True)
        wrap(draw, 77, 637, "Normalize perimeter telemetry and recover the original evidence", 63, 42, muted)
        text(draw, 78, 868, "Rust  /  OCSF 1.9.0  /  Offline deployment", 31, mint)
    elif kind == "benchmark":
        text(draw, 75, 145, title, 57, white, True)
        cards = [
            (f"{report['eventsPerSecond']:,.0f}/s", "Broker admissions"),
            (f"{(report['latencyMs']['p95'] or 0)/1000:.2f} s", "p95 search visibility"),
            (f"{report['archiveDelta']:,}", "Captures archived"),
        ]
        for index, (value, caption) in enumerate(cards):
            x = 75 + index * 604
            draw.rounded_rectangle((x, 320, x+546, 578), radius=18, fill=background, outline=line, width=2)
            text(draw, x+24, 360, value, 75, mint, True)
            text(draw, x+26, 482, caption, 32, white)
        wrap(draw, 79, 675, detail, 89, 34, muted)
    elif kind == "closing":
        text(draw, 76, 192, title, 69, white, True)
        text(draw, 76, 360, "github.com/charan22-eng/", 55, mint, True)
        text(draw, 76, 431, "replayable-log-pipeline", 55, mint, True)
        wrap(draw, 77, 592, detail, 72, 39, muted)
    else:
        text(draw, 61, 108, title, 44, white, True)
        image = Image.open(screenshots / screenshot).convert("RGB")
        image.thumbnail((1248, 780), Image.Resampling.LANCZOS)
        x, y = 60, 180
        draw.rounded_rectangle((x-3, y-3, x+image.width+3, y+image.height+3), radius=10, outline=line, width=3)
        frame.paste(image, (x, y))
        start = x + image.width + 48
        draw.line((start, 246, 1831, 246), fill=mint, width=3)
        wrap(draw, start, 282, detail, 28, 34, white)
    text(draw, 63, 1026, "Public documentation and synthetic source records", 21, muted)
    return frame


cards = [
    (13, 1, "Replayable Log Pipeline", "", None, "opening"),
    (11, 2, "Capture mixed perimeter telemetry", "The archive verifies original bytes before workers map any fields.", "01-overview.png", "screen"),
    (10, 2, "A single query across devices", "Filter blocked traffic from the same endpoint across vendor feeds.", "02-cross-vendor.png", "screen"),
    (11, 3, "Inspect the parser decision", "Each field exposes the mapping input, conversion, and result.", "03-lineage.png", "screen"),
    (9, 3, "Retrieve the original frame", "The same capture ID links to exact bytes and a signed evidence bundle.", "04-original.png", "screen"),
    (11, 4, "Validate the changed WAF layout", "The candidate maps remote_ip as well as client_ip.", "05-parser.png", "screen"),
    (19, 4, "Compare the same archived captures", "Replay recovers quarantined records and keeps their original hashes.", "06-replay.png", "screen"),
    (11, 5, "Export the reviewed dataset", "Search the published result or read committed Parquet files in DuckDB.", "07-dataset.png", "screen"),
    (10, 5, "Single-host benchmark", f"{report['durationSeconds']} seconds at {report['offeredRate']:,} offered events per second with {report['workers']} workers. The release includes the measurement and capacity model.", None, "benchmark"),
    (10, 6, "Run the evaluation release", "Setup guide, source code, verified demo and signed deployment bundle.", None, "closing"),
]
assert sum(row[0] for row in cards) == 115
visuals = []
for index, (length, _, title, detail, screenshot, kind) in enumerate(cards):
    still = staging / f"frame-{index:02d}.png"
    stage(title, detail, screenshot, kind).save(still)
    out = staging / f"clip-{index:02d}.mp4"
    subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-loop", "1", "-framerate", "24",
                    "-i", str(still), "-t", str(length), "-c:v", "libx264", "-threads", "2",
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
