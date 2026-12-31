"""Run with python -B -m unittest from this directory."""
from contextlib import nullcontext, redirect_stderr
import io
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import align


class AlignmentTests(unittest.TestCase):
    def setUp(self):
        self.frames = "frame,ticks,through\n30,70000,0\n31,240000,2\n32,700000,3\n"
        self.marks = "kind,x,y\nmove,0,1\nclick,.25,.75\nrefused,1,0\n"
        self.output = io.StringIO()

    def run_capture(self, pts=(400, 570, 1030), base="1/10000", existing=False):
        data = {"streams": [{"time_base": base}], "frames": [{"pts": p} for p in pts]}

        def open_stream(path, mode="r", **options):
            if path.name == "events.jsonl":
                self.assertEqual(mode, "x")
                if existing:
                    raise FileExistsError(path)
                return nullcontext(self.output)
            return io.StringIO({"frames.csv": self.frames, "marks.csv": self.marks}[path.name])

        with patch.object(align.subprocess, "run") as probe, patch.object(Path, "open", open_stream), \
                patch.object(Path, "exists", return_value=self.marks is not None):
            probe.return_value.returncode = 0
            probe.return_value.stderr = b""
            probe.return_value.stdout = json.dumps(data).encode()
            return align.run(Path("capture"))

    def test_vfr_offsets_and_shared_frames(self):
        self.assertEqual(self.run_capture(), (3, 3))
        self.assertEqual([json.loads(line) for line in self.output.getvalue().splitlines()], [
            dict(t=0.017, kind="move", x=0, y=1),
            dict(t=0.017, kind="click", x=0.25, y=0.75),
            dict(t=0.063, kind="refused", x=1, y=0),
        ])

    def test_no_marks(self):
        self.frames = "frame,ticks,through\n1,0,0\n"
        for self.marks in (None, "kind,x,y\n"):
            self.assertEqual(self.run_capture((12,)), (1, 0))
            self.assertEqual(self.output.getvalue(), "")

    def test_first_frame_mark(self):
        self.frames = "frame,ticks,through\n1,100000,1\n"
        self.marks = "kind,x,y\ndouble_click,1,0\n"
        self.assertEqual(self.run_capture((-100,)), (1, 1))
        self.assertEqual(json.loads(self.output.getvalue())["t"], 0)

    def test_tolerance_and_actual_pts(self):
        self.run_capture((400, 580, 1030))
        self.assertEqual(json.loads(self.output.getvalue().splitlines()[0])["t"], 0.018)
        with self.assertRaises(ValueError):
            self.run_capture((400, 581, 1030))
        self.frames = "frame,ticks,through\n1,0,1\n2,300000,3\n"
        self.run_capture((10, 14), "1/100")
        with self.assertRaises(ValueError):
            self.run_capture((10, 15), "1/100")

    def test_bad_media(self):
        for pts in ((), (400, 570), (400, 400, 1030), (400, 399, 1030), (400, None, 1030)):
            with self.subTest(pts=pts), self.assertRaises(ValueError):
                self.run_capture(pts)
        for base in ("0/1", "1/0", "invalid"):
            with self.subTest(base=base), self.assertRaises(ValueError):
                self.run_capture(base=base)

    def test_bad_frame_log(self):
        original = self.frames
        for old, new in (("frame,", "id,"), ("31,", "32,"), ("31,", "30,"),
                         ("240000", "70000"), ("240000", "69999"), ("240000", "0.1"),
                         (",2\n", ",4\n"), (",3\n", ",1\n"), (",3\n", ",2\n"),
                         (",2\n", ",-1\n"), (",3\n", ",3,4\n")):
            self.frames = original.replace(old, new)
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                self.run_capture()
        self.assertEqual(self.output.getvalue(), "")

    def test_bad_marks(self):
        for row in ("up,1,0", "click,1", "move,nan,0", "move,0,inf", "click,1.1,0", "move,0,-1"):
            self.marks = f"kind,x,y\n{row}\nmove,0,1\nrefused,0,0\n"
            with self.subTest(row=row), self.assertRaises(ValueError):
                self.run_capture()
        self.assertEqual(self.output.getvalue(), "")

    def test_cursor_and_visible_marks(self):
        self.marks = (
            "kind,x,y,cursor,visible\n"
            "move,0,1,hand,true\n"
            "click,.25,.75,,\n"
            "refused,1,0,arrow,false\n"
        )
        self.assertEqual(self.run_capture(), (3, 3))
        self.assertEqual([json.loads(line) for line in self.output.getvalue().splitlines()], [
            dict(t=0.017, kind="move", x=0, y=1, cursor="hand", visible=True),
            dict(t=0.017, kind="click", x=0.25, y=0.75),
            dict(t=0.063, kind="refused", x=1, y=0, cursor="arrow", visible=False),
        ])

    def test_bad_cursor_and_visible_marks(self):
        for row in ("move,0,1, ,true", "move,0,1,hand,yes", "move,0,1,hand,True", "move,0,1,hand", "move,0,1"):
            self.marks = f"kind,x,y,cursor,visible\n{row}\nclick,.25,.75,,\nrefused,1,0,,\n"
            with self.subTest(row=row), self.assertRaises(ValueError):
                self.run_capture()
        self.marks = "kind,x,y,cursor\nmove,0,1,hand\nclick,.25,.75,\nrefused,1,0,\n"
        with self.assertRaises(ValueError):
            self.run_capture()
        self.assertEqual(self.output.getvalue(), "")

    def test_existing_output(self):
        with self.assertRaises(FileExistsError):
            self.run_capture(existing=True)

    def test_probe_error_exits_nonzero(self):
        with patch.object(sys, "argv", ["align.py", "capture"]), \
                patch.object(align.subprocess, "run", side_effect=FileNotFoundError("ffprobe")), \
                redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
            align.main()
        self.assertNotEqual(error.exception.code, 0)


if __name__ == "__main__":
    unittest.main()
