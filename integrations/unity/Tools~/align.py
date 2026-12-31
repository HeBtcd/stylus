"""Validate video.mp4 against frames.csv and align optional marks.csv to displayed frames."""
import argparse
import csv
from fractions import Fraction
import json
from pathlib import Path
import subprocess


TICKS_PER_SECOND = 10_000_000
KINDS = {"move", "click", "double_click", "refused"}


def probe(video):
    result = subprocess.run(
        ["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
         "stream=time_base:frame=pts", "-of", "json", str(video.resolve())],
        capture_output=True, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )
    if result.returncode or result.stderr.strip():
        raise ValueError("ffprobe failed: " + result.stderr.decode(errors="replace").strip())
    data = json.loads(result.stdout)
    try:
        base = Fraction(data["streams"][0]["time_base"])
        pts = [frame["pts"] for frame in data["frames"]]
    except (KeyError, IndexError, TypeError, ValueError, ZeroDivisionError) as exc:
        raise ValueError("missing or invalid video time base or frame PTS") from exc
    if base <= 0 or not pts or any(type(p) is not int for p in pts):
        raise ValueError("expected a positive video time base and integer frame PTS")
    if any(b <= a for a, b in zip(pts, pts[1:])):
        raise ValueError("video PTS must strictly increase in display order")
    return base, pts


def rows(path, header):
    with path.open(encoding="utf-8-sig", newline="") as stream:
        reader = csv.reader(stream, strict=True)
        if next(reader, None) != header:
            raise ValueError(f"{path.name} requires header {','.join(header)}")
        for row in reader:
            if len(row) != len(header):
                raise ValueError(f"{path.name} line {reader.line_num}: wrong column count")
            yield row


def read_marks(path):
    marks = []
    if path.exists():
        with path.open(encoding="utf-8-sig", newline="") as stream:
            reader = csv.reader(stream, strict=True)
            header = next(reader, None)
            if header not in (["kind", "x", "y"], ["kind", "x", "y", "cursor", "visible"]):
                raise ValueError("marks.csv requires header kind,x,y or kind,x,y,cursor,visible")
            has_cursor_cols = len(header) == 5
            for row in reader:
                line = reader.line_num
                if len(row) != len(header):
                    raise ValueError(f"marks.csv line {line}: wrong column count")
                kind, x_raw, y_raw = row[0], row[1], row[2]
                x, y = float(x_raw), float(y_raw)
                if kind not in KINDS or not (0 <= x <= 1 and 0 <= y <= 1):
                    raise ValueError(f"marks.csv line {line}: invalid kind or coordinates")
                cursor = None
                visible = None
                if has_cursor_cols:
                    raw_cursor, raw_visible = row[3], row[4]
                    if raw_cursor != "":
                        if raw_cursor.strip() == "":
                            raise ValueError(f"marks.csv line {line}: invalid cursor")
                        cursor = raw_cursor
                    if raw_visible != "":
                        if raw_visible == "true":
                            visible = True
                        elif raw_visible == "false":
                            visible = False
                        else:
                            raise ValueError(f"marks.csv line {line}: invalid visible flag")
                marks.append((kind, x, y, cursor, visible))
    return marks


def align(frames, marks, base, pts):
    if len(frames) != len(pts):
        raise ValueError(f"frame count mismatch: {len(frames)} logged, {len(pts)} decoded")
    tolerance = max(Fraction(1, 1000), base)
    events = []
    for i, row in enumerate(frames):
        if not all(value.isascii() and value.isdecimal() for value in row):
            raise ValueError(f"frames.csv line {i + 2}: expected nonnegative integers")
        frame, ticks, through = map(int, row)
        if i == 0:
            origin = ticks
        elif frame != previous_frame + 1 or ticks <= previous_ticks:
            raise ValueError(f"frames.csv line {i + 2}: frame gap or non-increasing ticks")
        previous_frame, previous_ticks = frame, ticks
        elapsed = (pts[i] - pts[0]) * base
        if abs(elapsed - Fraction(ticks - origin, TICKS_PER_SECOND)) > tolerance:
            raise ValueError(f"Unity frame {frame}: recorder time differs from video PTS")
        if not len(events) <= through <= len(marks):
            raise ValueError(f"Unity frame {frame}: invalid cumulative mark count")
        while len(events) < through:
            kind, x, y, cursor, visible = marks[len(events)]
            event = dict(t=float(elapsed), kind=kind, x=x, y=y)
            if cursor is not None:
                event["cursor"] = cursor
            if visible is not None:
                event["visible"] = visible
            events.append(event)
    if len(events) != len(marks):
        raise ValueError("marks remain after the last video frame")
    return events


def run(directory):
    base, pts = probe(directory / "video.mp4")
    frames = list(rows(directory / "frames.csv", ["frame", "ticks", "through"]))
    marks = read_marks(directory / "marks.csv")
    events = align(frames, marks, base, pts)
    if events:
        with (directory / "events.jsonl").open("x", encoding="utf-8", newline="\n") as out:
            for event in events:
                out.write(json.dumps(event, separators=(",", ":")) + "\n")
    return len(pts), len(events)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    try:
        frames, events = run(args.directory)
    except (OSError, ValueError, csv.Error) as exc:
        parser.error(str(exc))
    print(f"Verified {frames} frames, aligned {events} events.")


if __name__ == "__main__":
    main()
