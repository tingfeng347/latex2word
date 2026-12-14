"""Stage a project, bind its file inventory, and find the TeX entry point."""
import hashlib
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import zipfile

from run_files import sha256

MAX_FILES, MAX_BYTES = 10000, 512 * 1024 * 1024


def snapshot(project):
    project = Path(project)
    files, size = [], 0
    for path in sorted(project.rglob("*")):
        if ".git" in path.relative_to(project).parts:
            continue
        if path.is_symlink():
            raise ValueError(f"symlink in project: {path.relative_to(project)}")
        if path.is_file():
            size += path.stat().st_size
            if len(files) >= MAX_FILES or size > MAX_BYTES:
                raise ValueError("project exceeds file/byte limit")
            files.append({"path": path.relative_to(project).as_posix(), "sha256": sha256(path), "size": path.stat().st_size})
        elif not path.is_dir():
            raise ValueError(f"non-regular project entry: {path}")
    tree = hashlib.sha256("".join(f"{f['path']}\0{f['sha256']}\n" for f in files).encode()).hexdigest()
    return {"files": files, "tree_sha256": tree, "bytes": size}


def extract_zip(archive, destination):
    with zipfile.ZipFile(archive) as z:
        entries, total, seen = z.infolist(), 0, set()
        if len(entries) > MAX_FILES:
            raise ValueError("too many archive entries")
        for entry in entries:
            name, mode = entry.filename, entry.external_attr >> 16
            p = PurePosixPath(name)
            if not name or not p.parts or "\\" in name or p.is_absolute() or ".." in p.parts or re.match(r"^[A-Za-z]:", name):
                raise ValueError(f"unsafe archive path: {name!r}")
            if stat.S_IFMT(mode) not in (0, stat.S_IFREG, stat.S_IFDIR):
                raise ValueError(f"non-regular archive entry: {name!r}")
            key = p.as_posix().rstrip("/")
            if key in seen:
                raise ValueError(f"duplicate archive path: {name!r}")
            seen.add(key)
            total += entry.file_size
            if total > MAX_BYTES:
                raise ValueError("archive exceeds uncompressed byte limit")
        regular = {PurePosixPath(e.filename).as_posix() for e in entries if not e.is_dir()}
        if any(parent.as_posix() in regular for e in entries for parent in PurePosixPath(e.filename).parents if parent.parts):
            raise ValueError("archive has a file/directory path conflict")
        # Validate the entire directory before the first extraction write.
        for entry in entries:
            p = PurePosixPath(entry.filename)
            if ".git" in p.parts or "__MACOSX" in p.parts:
                continue
            target = destination.joinpath(*p.parts)
            if entry.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with z.open(entry) as source, target.open("xb") as dest:
                    shutil.copyfileobj(source, dest)


def read_tex(path):
    """Inspect ASCII build hints; actual source decoding belongs to converter/TeX.

    The one-to-one legacy view is only used to find documentclass/engine
    markers. In particular a chapter may inherit its parent's encoding.
    """
    raw = Path(path).read_bytes()
    if raw.startswith((b"\xff\xfe", b"\xfe\xff")):
        return raw.decode("utf-16")
    try:
        return raw.decode("utf-8-sig")
    except UnicodeDecodeError:
        return raw.decode("latin-1")


def detect_main(project, explicit=None):
    project = Path(project).resolve()
    if explicit:
        main = (project / explicit).resolve()
        if not main.is_relative_to(project) or not main.is_file() or main.suffix.lower() != ".tex":
            raise ValueError("main must be a .tex file inside project")
        return main
    candidates = []
    for path in sorted(project.rglob("*.tex")):
        text = re.sub(r"(?m)(?<!\\)%.*$", "", read_tex(path))
        if re.search(r"\\documentclass(?:\s*\[[^]]*\])?\s*\{", text):
            candidates.append(path)
    if len(candidates) != 1:
        raise ValueError(f"specify --main; candidates={[p.relative_to(project).as_posix() for p in candidates]}")
    return candidates[0]


def prepare(source, destination, main=None, frozen=None):
    source, destination = Path(source).resolve(), Path(destination).resolve()
    if source.is_dir():
        if destination.is_relative_to(source):
            raise ValueError("output must be outside input project")
        before = snapshot(source)
        shutil.copytree(source, destination, ignore=shutil.ignore_patterns(".git"))
        after = snapshot(destination)
        if before != after:
            raise ValueError("source changed while staging")
    elif source.is_file() and zipfile.is_zipfile(source):
        destination.mkdir(parents=True)
        extract_zip(source, destination)
        after = snapshot(destination)
    else:
        raise ValueError("input must be a complete project directory or ZIP")
    if frozen and (after["tree_sha256"] != frozen.get("tree_sha256") or after["files"] != frozen.get("files")):
        raise ValueError("frozen input identity differs; refusing changed/contaminated corpus")
    return detect_main(destination, main), after


def choose_engine(main):
    text = read_tex(main)
    hint = re.search(r"(?im)^%\s*!\s*TEX\s+program\s*=\s*(pdflatex|xelatex|lualatex)", text)
    return hint.group(1).lower() if hint else ("xelatex" if re.search(r"fontspec|xeCJK|ctex", text) else "pdflatex")
