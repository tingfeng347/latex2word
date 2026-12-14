"""File identities and transactional JSON publication shared by all entry points."""
import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from run_files import file_info, write_json


class RunFileTests(unittest.TestCase):
    def test_identity_hashes_exact_utf8_record_without_reading_it_all_at_once(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'run' / 'progress.json'
            write_json(path, {'name': '测试'})
            expected = '{\n  "name": "测试"\n}\n'.encode()
            self.assertEqual(path.read_bytes(), expected)
            with patch.object(Path, 'read_bytes', side_effect=AssertionError('use streaming I/O')):
                self.assertEqual(file_info(str(path)), {
                    'path': str(path), 'sha256': hashlib.sha256(expected).hexdigest(), 'bytes': len(expected),
                })

    def test_failed_publish_preserves_old_record_and_removes_only_its_temp_file(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'job.json'
            path.write_text('old')
            other = path.with_suffix('.tmp')
            other.write_text('another writer')
            with patch.object(Path, 'replace', side_effect=OSError('publish failed')):
                with self.assertRaisesRegex(OSError, 'publish failed'):
                    write_json(path, {'status': 'ready'})
            self.assertEqual(path.read_text(), 'old')
            self.assertEqual(other.read_text(), 'another writer')
            self.assertEqual(set(path.parent.iterdir()), {path, other})
