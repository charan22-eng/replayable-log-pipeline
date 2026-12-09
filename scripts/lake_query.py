"""Query only Parquet objects listed by a committed dataset manifest."""
import argparse
import contextlib
import pathlib
import tempfile
import urllib.parse

import duckdb

from smoke import Pipeline, ROOT

parser = argparse.ArgumentParser()
parser.add_argument("--url", default="http://127.0.0.1:8080")
parser.add_argument("--dataset", default="live")
parser.add_argument("--query", type=pathlib.Path, default=ROOT / "analytics" / "features.sql")
parser.add_argument("--csv", type=pathlib.Path)
options = parser.parse_args()
connection = duckdb.connect()
connection.execute("SET TimeZone='UTC'")
api = Pipeline(options.url)
dataset = urllib.parse.quote(options.dataset, safe="")
manifest = api.request(f"/api/v1/datasets/{dataset}/manifest", role="VIEWER")
with contextlib.ExitStack() as cleanup:
    staging = pathlib.Path(cleanup.enter_context(tempfile.TemporaryDirectory()))
    files = []
    for index, item in enumerate(manifest["files"]):
        if item["rows"]:
            path = staging / f"{index:08d}.parquet"
            path.write_bytes(api.request(item["href"], role="VIEWER", binary=True))
            files.append(str(path))
    if not files:
        raise SystemExit("The manifest contains no rows.")
    connection.read_parquet(files).create_view("perimeter_events")
    output = connection.sql(options.query.read_text(encoding="utf-8"))
    if options.csv:
        output.write_csv(str(options.csv))
    else:
        output.show()
