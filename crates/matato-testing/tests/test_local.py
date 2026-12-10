import io
import json
from pathlib import Path
import runpy
import subprocess as sp
import tarfile
import tempfile
import unittest
from unittest.mock import Mock, patch


LOCAL = Path(__file__).resolve().parents[1] / 'src' / 'local.py'


def report_archive(snapshot):
    report = json.dumps(snapshot).encode()
    bundle = io.BytesIO()
    with tarfile.open(fileobj=bundle, mode='w') as archive:
        member = tarfile.TarInfo('latest.json')
        member.size = len(report)
        archive.addfile(member, io.BytesIO(report))
    return bundle.getvalue()


class CancellationTests(unittest.TestCase):
    def setUp(self):
        module = runpy.run_path(str(LOCAL))
        self.local = module['phase'].__globals__

    def test_interrupted_phase_preserves_normal_exit_and_marks_signal(self):
        for status, expected in [(3, 3), (143, None), (-15, None)]:
            with self.subTest(status=status), patch.object(sp, 'Popen') as popen:
                child = popen.return_value.__enter__.return_value
                child.wait.side_effect = [KeyboardInterrupt, status]
                with patch.dict(self.local, CID='test', guest=Mock()):
                    self.assertEqual(self.local['phase']('run', 60, 'matato-testing'), expected)

    def test_signalled_phase_recovers_report_without_hiding_runner_error(self):
        for error, code in [(None, 2), ('runner failed', 3)]:
            with self.subTest(error=error), tempfile.TemporaryDirectory() as root:
                project = Path(root)
                (project / '.matato-testing').mkdir()
                snapshot = {'status': 'blocked', 'runner_error': error}
                phase = Mock(side_effect=[0, None, 0])
                guest = Mock(return_value=Mock(stdout=report_archive(snapshot)))
                with patch.dict(self.local, PROJECT=project, SELECTION=['--all'],
                                upload=Mock(), phase=phase, guest=guest):
                    self.assertEqual(self.local['replay'](), code)
                latest = project / '.matato-testing/results/latest.json'
                self.assertEqual(json.loads(latest.read_bytes()), snapshot)
                self.assertEqual(phase.call_args.args[-1], 'stop')
