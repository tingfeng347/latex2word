"""Explicit math-symbol overrides at the complete-project process boundary."""
import unittest
import subprocess
import sys

import project_pipeline as pipeline

import test_project_pipeline as support


class MathSymbolPipelineTests(unittest.TestCase):
    def setUp(self):
        self.fixture = support.ProjectPipelineTests(methodName="runTest")
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)

    def test_math_overrides_are_forwarded_independently_and_recorded(self):
        self.fixture.args.math_bold_style = "iso"
        self.fixture.args.math_sans_style = "italic"
        result, commands = self.fixture.simulated_run()
        command = next(argv for argv in commands if argv[0] == str(self.fixture.converter))
        self.assertIn("--math-bold-style", command)
        self.assertEqual(command[command.index("--math-bold-style") + 1], "iso")
        self.assertEqual(command[command.index("--math-sans-style") + 1], "italic")
        self.assertEqual(result["conversion_input"]["math_symbol_overrides"], {
            "math_bold_style": "iso", "math_sans_style": "italic"})

    def test_omitted_choices_remain_omitted_in_the_converter_command(self):
        result, commands = self.fixture.simulated_run()
        command = next(argv for argv in commands if argv[0] == str(self.fixture.converter))
        self.assertNotIn("--math-bold-style", command)
        self.assertNotIn("--math-sans-style", command)
        self.assertEqual(result["conversion_input"]["math_symbol_overrides"], {})

    def test_each_choice_is_forwarded_without_inventing_its_peer(self):
        for name, value, peer in (("math_bold_style", "iso", "--math-sans-style"),
                                  ("math_sans_style", "italic", "--math-bold-style")):
            with self.subTest(name=name):
                fixture = support.ProjectPipelineTests(methodName="runTest")
                fixture.setUp()
                self.addCleanup(fixture.doCleanups)
                setattr(fixture.args, name, value)
                result, commands = fixture.simulated_run()
                command = next(argv for argv in commands if argv[0] == str(fixture.converter))
                flag = "--" + name.replace("_", "-")
                self.assertEqual(command[command.index(flag) + 1], value)
                self.assertNotIn(peer, command)
                self.assertEqual(result["conversion_input"]["math_symbol_overrides"], {name: value})

    def cli(self, kind, *args):
        return subprocess.run([sys.executable, str(pipeline.ROOT / "scripts/project_pipeline.py"),
                               kind, str(self.fixture.project), *args],
                              capture_output=True, text=True)

    def test_project_and_batch_cli_accept_both_choices(self):
        for kind in ("project", "batch"):
            with self.subTest(kind=kind):
                # Stop at the existing timeout boundary after argparse has
                # validated both choices, before any expensive external work.
                result = self.cli(kind, "--math-bold-style", "iso", "--math-sans-style", "italic",
                                  "--timeout", "0")
                self.assertEqual(result.returncode, 2)
                self.assertIn("timeout must be positive", result.stderr)
                self.assertNotIn("unrecognized arguments", result.stderr)

    def test_invalid_choices_are_rejected_by_both_cli_entry_points(self):
        for kind in ("project", "batch"):
            for flag, value in (("--math-bold-style", "upright"), ("--math-sans-style", "iso")):
                with self.subTest(kind=kind, flag=flag):
                    result = self.cli(kind, flag, value)
                    self.assertEqual(result.returncode, 2)
                    self.assertIn("invalid choice", result.stderr)

    def test_fixed_layout_mode_rejects_symbol_overrides(self):
        result = self.cli("project", "--mode", "pdf-layout", "--math-bold-style", "iso")
        self.assertEqual(result.returncode, 2)
        self.assertIn("math symbol style overrides require --mode native", result.stderr)


if __name__ == "__main__":
    unittest.main()
