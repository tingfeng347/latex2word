"""Paths and progress stages shared by the CLI and the local workbench."""
from pathlib import Path

APP_DIR = Path(__file__).resolve().parents[1]
ROOT = APP_DIR.parents[1]
STAGES = ("prepare", "reference", "convert", "render", "verify", "metrics")
