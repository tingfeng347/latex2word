#!/usr/bin/env python3
"""Trusted local LaTeX project/ZIP -> DOCX -> target PDF -> measured acceptance.

This is a local evaluation harness, not a hostile-TeX sandbox or HTTP service.
Typography adjustments are reviewed by the current agent against measured exports.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import importlib.metadata
import json
import math
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import signal
import stat
import subprocess
import sys
import time
import zipfile

import resolved_layout

APP_DIR = Path(__file__).resolve().parent
ROOT = APP_DIR.parents[1]
MAX_FILES, MAX_BYTES = 10000, 512 * 1024 * 1024
STAGES = ("prepare", "reference", "convert", "render", "verify", "metrics")
SOURCE_DATE_EPOCH = "315532800"
MAX_REFERENCE_PASSES = 8


class PipelineInterrupted(Exception):
    def __init__(self, signum):
        self.signum = signum
        super().__init__(f"pipeline interrupted by signal {signum}")


@contextmanager
def interruption_signals():
    """Unwind the active stage so its isolated subprocess can be reaped."""
    def interrupt(signum, _frame):
        raise PipelineInterrupted(signum)
    previous = {sig: signal.signal(sig, interrupt) for sig in (signal.SIGTERM, signal.SIGINT)}
    try:
        yield
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)


def now():
    return datetime.now(timezone.utc).isoformat()


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write_json(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    temporary.replace(path)


def file_info(path):
    path = Path(path)
    return {"path": str(path), "sha256": sha(path), "bytes": path.stat().st_size}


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
            files.append({"path": path.relative_to(project).as_posix(), "sha256": sha(path), "size": path.stat().st_size})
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


def run_process(argv, cwd, log, timeout, env=None, allowed=(0,)):
    start = time.monotonic()
    with Path(log).open("wb") as stream:
        proc = subprocess.Popen([str(a) for a in argv], cwd=cwd, env=env, stdout=stream, stderr=subprocess.STDOUT, start_new_session=os.name != "nt")
        try:
            code = proc.wait(timeout=timeout)
        except BaseException as error:
            # Every command owns its own session. Killing only the runner's
            # process group would otherwise leave TeX or the UI worker alive.
            try:
                if os.name == "nt":
                    proc.kill()
                else:
                    os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait()
            if isinstance(error, subprocess.TimeoutExpired):
                raise TimeoutError(f"command exceeded {timeout}s; see {log}") from error
            raise
    result = {"argv": [str(a) for a in argv], "cwd": str(cwd), "exit_code": code, "seconds": round(time.monotonic() - start, 3), "log": str(log)}
    if code not in allowed:
        raise RuntimeError(json.dumps(result, ensure_ascii=False))
    return result


def pdf_info(path):
    import pdfplumber
    with pdfplumber.open(path) as pdf:
        if not pdf.pages:
            raise ValueError("PDF has no pages")
        return {**file_info(path), "pages": len(pdf.pages)}


def choose_engine(main):
    text = read_tex(main)
    hint = re.search(r"(?im)^%\s*!\s*TEX\s+program\s*=\s*(pdflatex|xelatex|lualatex)", text)
    return hint.group(1).lower() if hint else ("xelatex" if re.search(r"fontspec|xeCJK|ctex", text) else "pdflatex")


def evaluation_environment():
    env = os.environ.copy()
    # TeX does not apply SOURCE_DATE_EPOCH to \today without FORCE_SOURCE_DATE.
    # Keep reference and converter on the same calendar day, not just metadata.
    env.update({"SOURCE_DATE_EPOCH": SOURCE_DATE_EPOCH, "FORCE_SOURCE_DATE": "1", "TZ": "UTC"})
    return env


def prepare_missing_eps(project, main, build, tex_log, timeout, env, prepared):
    """Materialize only the local EPS dependency requested by a failed TeX pass.

    Commands printed by TeX are never executed. Paths come from epstopdf's
    dependency diagnostic, are checked against the input/build roots, and feed
    a fixed argv. Generated assets stay outside the immutable staged project.
    """
    if not Path(tex_log).is_file():
        return None
    text = Path(tex_log).read_text(errors="replace")
    flat = text.replace("\n", "")
    requests = list(re.finditer(
        r"Package epstopdf Info: Source file: <([^>]+)>.*?Output file: <([^>]+)>", flat))
    missing = re.findall(r"File [`']([^`']+-eps-converted-to\.pdf)' not found", flat)
    if not requests or not missing:
        return None
    request = next((match for match in reversed(requests) if match[2] in missing), None)
    if request is None:
        return None
    source = (main.parent / request[1]).resolve()
    if not source.is_file():
        # graphicspath may be omitted from epstopdf's Source diagnostic. Use
        # TeX's actual recorder inputs instead of guessing among project files.
        recorder = build / (main.stem + ".fls")
        candidates = set()
        for line in recorder.read_text(errors="replace").splitlines() if recorder.exists() else []:
            if not line.startswith("INPUT "):
                continue
            path = (main.parent / line[6:]).resolve()
            if (path.is_file() and path.suffix.lower() == ".eps"
                    and (path == source or path.as_posix().endswith("/" + request[1]))):
                candidates.add(path)
        if len(candidates) == 1:
            source = candidates.pop()
    output_path = PurePosixPath(request[2])
    if (not source.is_relative_to(project) or source.suffix.lower() != ".eps"
            or not source.is_file() or source.is_symlink()):
        raise ValueError(f"EPS dependency is not a local regular project file: {request[1]}")
    if output_path.is_absolute() or ".." in output_path.parts or "\\" in request[2]:
        raise ValueError(f"EPS output must stay inside reference build: {request[2]}")
    output = build.joinpath(*output_path.parts).resolve()
    if not output.is_relative_to(build) or str(output) in prepared or output.exists():
        raise ValueError(f"EPS preparation made no progress or would overwrite an asset: {request[2]}")
    executable = shutil.which("epstopdf")
    if not executable:
        raise ValueError("EPS reference dependency requires epstopdf and Ghostscript; TeX shell escape remains disabled")
    output.parent.mkdir(parents=True, exist_ok=True)
    record = {"kind": "eps-to-pdf", "relative_source": source.relative_to(project).as_posix(),
              "source": file_info(source), "requested_output": request[2]}
    record["command"] = run_process(
        [executable, "--safer", "--outfile=" + str(output), source],
        build, build / f"eps-{len(prepared) + 1}.log", timeout, env)
    record["output"] = pdf_info(output)
    prepared.add(str(output))
    return record


def bibliography_aux_signature(aux):
    """Hash only BibTeX inputs, ignoring labels/page records that settle later."""
    text = Path(aux).read_text(errors="replace")
    directives = re.findall(r"\\(?:citation|bibdata|bibstyle)\s*\{[^}]*\}", text)
    return hashlib.sha256("\n".join(directives).encode("utf-8")).hexdigest()


def bibliography_aux_jobs(build):
    """Return independent BibTeX jobs found in this fresh reference build."""
    build = Path(build).resolve()
    jobs = []
    for aux in sorted(build.rglob("*.aux")):
        if aux.is_symlink() or not aux.is_file():
            continue
        text = aux.read_text(errors="replace")
        if not re.search(r"\\bibdata\s*\{", text):
            continue
        relative = aux.relative_to(build)
        jobs.append((relative.with_suffix("").as_posix(), relative.as_posix(), bibliography_aux_signature(aux)))
    return jobs


def reference_index_jobs(build, main_stem):
    """Discover generated indexes, using glossary declarations rather than suffix guesses."""
    build = Path(build).resolve()
    jobs, glossary_inputs = [], set()
    aux = build / (main_stem + ".aux")
    text = aux.read_text(errors="replace") if aux.is_file() else ""
    declarations = re.findall(r"(?m)^\\@newglossary\{[^{}]*\}\{([^{}]*)\}\{([^{}]*)\}\{([^{}]*)\}", text)
    glossary_outputs, glossary_logs = [], []
    for log_suffix, output_suffix, input_suffix in declarations:
        for suffix in (log_suffix, output_suffix, input_suffix):
            if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", suffix):
                raise ValueError(f"unsupported glossary file extension {suffix!r}; see {aux}")
        source = build / (main_stem + "." + input_suffix)
        if source.is_symlink():
            raise ValueError(f"glossary input is not a regular generated file: {source.name}")
        glossary_inputs.add(source)
        if source.is_file() and source.stat().st_size:
            glossary_outputs.append(main_stem + "." + output_suffix)
            glossary_logs.append(main_stem + "." + log_suffix)
    if glossary_outputs:
        styles = re.findall(r"(?m)^\\@istfilename\{([^{}]+)\}", text)
        if len(styles) != 1:
            raise ValueError(f"glossary build requires one generated style declaration; see {aux}")
        style = build / styles[0]
        if (style.is_symlink() or not style.resolve().is_relative_to(build)
                or not style.is_file()):
            raise ValueError(f"glossary style must be generated inside reference build: {styles[0]}")
        inputs = [aux, style, *sorted(path for path in glossary_inputs
                                    if path.is_file() and path.stat().st_size)]
        jobs.append({"kind": "makeglossaries", "key": main_stem + ".aux",
                     "inputs": inputs, "outputs": glossary_outputs, "transcripts": glossary_logs,
                     "arguments": ["-d", str(build), "./" + main_stem]})
    for source in sorted(build.rglob("*.idx")):
        if source in glossary_inputs or source.is_symlink() or not source.is_file() or not source.stat().st_size:
            continue
        relative = source.relative_to(build).as_posix()
        jobs.append({"kind": "makeindex", "key": relative, "inputs": [source],
                     "outputs": [source.relative_to(build).with_suffix(".ind").as_posix()],
                     "transcripts": [source.relative_to(build).with_suffix(".ilg").as_posix()],
                     "arguments": ["./" + relative]})
    return jobs


def reference_aux_state(build, extra_files=()):
    """Snapshot TeX control/content files, including custom glossary extensions."""
    build = Path(build).resolve()
    paths = {build / relative for relative in extra_files}
    for pattern in ("*.aux", "*.bcf", "*.idx", "*.ind", "*.toc", "*.lof", "*.lot",
                    "*.out", "*.glo", "*.gls", "*.acn", "*.acr"):
        for path in sorted(build.rglob(pattern)):
            paths.add(path)
    return tuple((path.relative_to(build).as_posix(), sha(path))
                 for path in sorted(paths) if path.is_file() and not path.is_symlink())


def compile_reference(project, main, build, engine, timeout):
    project, main, build = Path(project).resolve(), Path(main).resolve(), Path(build).resolve()
    build.mkdir()
    executable = shutil.which(engine)
    if not executable:
        raise ValueError(f"TeX engine unavailable: {engine}")
    env = evaluation_environment()
    env.update({"openout_any": "p", "openin_any": "p"})
    for key in ("TEXINPUTS", "BIBINPUTS", "BSTINPUTS"):
        env[key] = str(project) + "//" + os.pathsep + env.get(key, "")
    env["TEXINPUTS"] = str(build) + "//" + os.pathsep + env["TEXINPUTS"]
    argv = [executable, "-no-shell-escape", "-interaction=nonstopmode", "-halt-on-error", "-file-line-error", "-recorder", "-output-directory=" + str(build), main.name]
    commands, asset_preparations, prepared = [], [], set()
    max_assets = sum(path.suffix.lower() == ".eps" for path in project.rglob("*") if path.is_file())

    def tex_pass(number):
        for attempt in range(max_assets + 1):
            name = f"pass-{number}" + (f"-asset-retry-{attempt}" if attempt else "")
            command = run_process(argv, main.parent, build / (name + ".log"), timeout, env, allowed=(0, 1))
            commands.append(command)
            if command["exit_code"] == 0:
                return
            asset = prepare_missing_eps(project, main, build, build / (main.stem + ".log"), timeout, env, prepared)
            if asset is None or attempt == max_assets:
                raise RuntimeError(json.dumps(command, ensure_ascii=False))
            asset["requested_in_pass"] = number
            asset_preparations.append(asset)
            write_json(build / "asset-preparations.json", asset_preparations)

    bibtex_signatures = {}
    bibliography_outputs = {}
    biber_signature = None
    auxiliary_signatures, auxiliary_outputs, auxiliary_files = {}, {}, set()

    def run_changed_bibliographies(round_number):
        nonlocal biber_signature
        bcf = build / (main.stem + ".bcf")
        if bcf.is_file():
            signature = sha(bcf)
            if signature == biber_signature:
                return False
            commands.append(run_process(
                ["biber", "--input-directory", build, "--output-directory", build, main.stem],
                main.parent, build / f"biber-{round_number}.log", timeout, env))
            output = build / (main.stem + ".bbl")
            bibliography_outputs[main.stem + ".bcf"] = {
                "kind": "biber", "aux_relative_path": main.stem + ".bcf",
                "relative_path": output.relative_to(build).as_posix(), "source": file_info(output)}
            biber_signature = signature
            return True

        ran_bibtex = False
        for stem, relative, signature in bibliography_aux_jobs(build):
            if bibtex_signatures.get(relative) == signature:
                continue
            safe_stem = re.sub(r"[^A-Za-z0-9_.-]+", "_", stem)
            commands.append(run_process(
                ["bibtex", stem], build, build / f"bibtex-{round_number}-{safe_stem}.log",
                timeout, env))
            output_relative = Path(relative).with_suffix(".bbl")
            bibliography_outputs[relative] = {
                "kind": "bibtex", "aux_relative_path": relative,
                "relative_path": output_relative.as_posix(),
                "source": file_info(build / output_relative)}
            bibtex_signatures[relative] = signature
            ran_bibtex = True
        return ran_bibtex

    def run_changed_indexes(round_number):
        ran = False
        for job in reference_index_jobs(build, main.stem):
            inputs = [path.relative_to(build).as_posix() for path in job["inputs"]]
            auxiliary_files.update(inputs + job["outputs"])
            signature = tuple((relative, sha(build / relative)) for relative in inputs)
            key = (job["kind"], job["key"])
            if auxiliary_signatures.get(key) == signature:
                continue
            executable = shutil.which(job["kind"])
            if not executable:
                raise ValueError(f"{job['kind']} is required for {', '.join(inputs)}; install the missing TeX tool")
            safe_stem = (re.sub(r"[^A-Za-z0-9_.-]+", "_", job["key"])[:80] + "-"
                         + hashlib.sha256(job["key"].encode()).hexdigest()[:12])
            input_files = [file_info(path) for path in job["inputs"]]
            commands.append(run_process(
                [executable, *job["arguments"]], build,
                build / f"{job['kind']}-{round_number}-{safe_stem}.log", timeout, env))
            for relative in job["transcripts"]:
                transcript = build / relative
                if not transcript.is_file():
                    raise ValueError(f"{job['kind']} did not produce required transcript: {relative}")
                if re.search(r"\b[1-9][0-9]*\s+(?:entries?\s+)?rejected\b",
                             transcript.read_text(errors="replace"), re.IGNORECASE):
                    raise ValueError(f"{job['kind']} rejected entries from {job['key']}; see {transcript}")
            for relative in job["outputs"]:
                output = build / relative
                if output.is_symlink() or not output.is_file():
                    raise ValueError(f"{job['kind']} did not produce required auxiliary output: {relative}")
                auxiliary_outputs[relative] = {"kind": job["kind"], "input_relative_paths": inputs,
                                               "inputs": input_files, "relative_path": relative,
                                               "source": file_info(output),
                                               "transcripts": [file_info(build / name)
                                                               for name in job["transcripts"]]}
            auxiliary_signatures[key] = signature
            write_json(build / "auxiliary-build.json", list(auxiliary_outputs.values()))
            ran = True
        return ran

    tex_pass(1)
    run_changed_bibliographies(1)
    run_changed_indexes(1)
    previous_state = reference_aux_state(build, auxiliary_files)
    reference_passes = 1
    converged = False
    for number in range(2, MAX_REFERENCE_PASSES + 1):
        tex_pass(number)
        reference_passes = number
        bibliography_ran = run_changed_bibliographies(number)
        indexes_ran = run_changed_indexes(number)
        current_state = reference_aux_state(build, auxiliary_files)
        if bibliography_ran or indexes_ran:
            previous_state = current_state
            continue
        if current_state == previous_state:
            converged = True
            break
        previous_state = current_state
    if not converged:
        raise ValueError(f"reference build did not converge after {MAX_REFERENCE_PASSES} TeX passes; see {build}")

    final_log = (build / (main.stem + ".log")).read_text(errors="replace")
    unresolved = [line for line in final_log.splitlines() if re.search(r"undefined references|Citation .+ undefined|Reference .+ undefined|No file .+\.bbl", line)]
    dependencies = {}
    fls = build / (main.stem + ".fls")
    for line in fls.read_text(errors="replace").splitlines() if fls.exists() else []:
        if line.startswith("INPUT "):
            path = Path(line[6:])
            path = path if path.is_absolute() else main.parent / path
            if path.is_file():
                dependencies[str(path.resolve())] = file_info(path.resolve())
    write_json(build / "dependencies.json", list(dependencies.values()))
    if unresolved:
        raise ValueError(f"reference has unresolved citations/references: {unresolved}; see {build}")
    layout = resolved_layout.collect(project, main, build, engine, executable, timeout, env,
                                     run_process, auxiliary_files=auxiliary_files)
    return {"engine": engine, "commands": commands, "asset_preparations": asset_preparations,
            "reference_passes": reference_passes, "reference_converged": converged,
            "bibliography_outputs": list(bibliography_outputs.values()),
            "auxiliary_outputs": list(auxiliary_outputs.values()),
            "pdf": pdf_info(build / (main.stem + ".pdf")), "dependencies": str(build / "dependencies.json"),
            "resolved_layout": layout}


def inspect_bbl(path):
    """Accept the traditional BibTeX form understood by the current converter."""
    path = Path(path)
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"bibliography must be a regular .bbl file: {path}")
    text = re.sub(r"(?m)(?<!\\)%.*$", "", path.read_text(encoding="utf-8-sig"))
    if re.search(r"\\(?:entry|datalist)\s*\{", text):
        raise ValueError(f"unsupported biblatex structured .bbl; native conversion cannot preserve it: {path}")
    begin = re.search(r"\\begin\{thebibliography\}.*?\}", text, re.S)
    end = text.find(r"\end{thebibliography}")
    body = text[begin.end():end] if begin and end >= begin.end() else ""
    entries = re.findall(r"\\bibitem\s*(?:\[(?:[^\[\]]|\[[^\]]*\])*\])?\s*\{([^}]*)\}", body)
    count = sum(bool(key.strip()) for key in entries)
    if not count:
        raise ValueError(f"unsupported or empty .bbl; expected traditional thebibliography with bibitem entries: {path}")
    return {**file_info(path), "format": "bibtex-thebibliography", "entries": count}


def prepare_native_input(project, main, build, derived, reference, tree, record):
    """Inject only this successful build's .bbl into a separately hashed copy.

    The original staged tree is immutable evidence. Independent outputs come
    only from recorded successful BibTeX jobs, never a later recursive BBL scan.
    Stale/competing files are removed only from the separately hashed copy.
    The mutable record deliberately survives an unsupported-format failure.
    """
    relative_main = main.relative_to(project)
    record.update({"schema_version": 1, "kind": "original-staged-project",
                   "project": str(project), "main": str(main),
                   "source_tree_sha256": tree["tree_sha256"],
                   "source_unchanged": snapshot(project) == tree})
    if not record["source_unchanged"]:
        raise ValueError("staged input tree changed during reference compilation")
    candidates = sorted(path for path in main.parent.iterdir()
                        if not path.name.startswith(".") and path.name.endswith(".bbl"))
    existing = [{"relative_path": path.relative_to(project).as_posix(),
                 **(file_info(path) if path.is_file() and not path.is_symlink()
                    else {"path": str(path), "kind": "non-regular-file"})}
                for path in candidates]
    bibliography = record["bibliography"] = {"status": "not_available",
                                               "existing_bbls": existing,
                                               "excluded_bbls": []}
    generated = build / (main.stem + ".bbl")
    outputs = reference.get("bibliography_outputs", []) if reference else []
    # Compatibility with prior stored records and simple test adapters. Fresh
    # runs always carry the explicit outputs captured immediately after BibTeX.
    if not outputs and generated.exists():
        outputs = [{"relative_path": generated.relative_to(build).as_posix(),
                    "aux_relative_path": main.stem + ".aux", "kind": "bibtex",
                    "source": file_info(generated)}]
    eligible = bool(reference and not reference.get("provided_reference") and outputs)
    if eligible:
        bibliography.update({"status": "validating-reference-bbl",
                             "source": file_info(generated) if generated.is_file() else {"path": str(generated)},
                             "reason": "successful current reference build provides authoritative formatted bibliography"})
        sources, names = [], set()
        for output in outputs:
            relative = PurePosixPath(output["relative_path"])
            if (relative.is_absolute() or ".." in relative.parts or relative.suffix != ".bbl"
                    or str(relative) in names):
                raise ValueError("invalid or duplicate recorded bibliography output path")
            names.add(str(relative))
            original = build / str(relative)
            if original.resolve() != build.resolve() / str(relative) or original.is_symlink():
                raise ValueError("recorded bibliography output must stay inside the fresh build")
            selected = inspect_bbl(original)
            if selected["sha256"] != output["source"]["sha256"]:
                raise ValueError("recorded reference bibliography changed after its BibTeX job")
            sources.append({"source": selected, "relative_path": str(relative),
                            "aux_relative_path": output["aux_relative_path"], "kind": output["kind"]})
        primary = next((source for source in sources if source["relative_path"] == main.stem + ".bbl"), sources[0])
        bibliography["source"] = primary["source"]
        shutil.copytree(project, derived)
        conversion_main = derived / relative_main
        conflicts = {path: identity for path, identity in zip(candidates, existing)}
        for source in sources:
            original = main.parent / source["relative_path"]
            if original.exists() and original not in conflicts:
                conflicts[original] = {"relative_path": original.relative_to(project).as_posix(),
                                       **file_info(original)}
        for path, identity in sorted(conflicts.items()):
            copy = derived / path.relative_to(project)
            if copy.is_dir():
                shutil.rmtree(copy)
            else:
                copy.unlink()
            bibliography["excluded_bbls"].append({**identity,
                "reason": "excluded from derived copy in favor of recorded current-reference bibliography outputs"})
        for source in sources:
            target = conversion_main.parent / source["relative_path"]
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source["source"]["path"], target)
            source["injected"] = file_info(target)
            if source["injected"]["sha256"] != source["source"]["sha256"]:
                raise ValueError("reference bibliography changed while preparing conversion copy")
        record.update({"kind": "derived-project", "project": str(derived),
                       "main": str(conversion_main), "tree": snapshot(derived),
                       "source_unchanged": snapshot(project) == tree})
        if not record["source_unchanged"]:
            raise ValueError("staged input tree changed while preparing derived conversion input")
        bibliography.update({"status": "reference-bbl-injected", "injected": primary["injected"],
                             "sources": sources,
                             "converter_confirmed": False})
        return conversion_main
    bibliography["reason"] = ("reference failed; partial build outputs are never injected" if not reference else
                                "provided reference PDF has no generated bibliography provenance"
                                if reference.get("provided_reference") else
                                "successful reference build produced no main .bbl")
    if len(candidates) > 1:
        bibliography["status"] = "ambiguous-existing-bbls"
        raise ValueError("ambiguous bibliography: multiple visible .bbl files beside main; "
                         "converter would silently fall back to .bib; see conversion_input.bibliography.existing_bbls")
    if candidates:
        bibliography["status"] = "validating-existing-bbl"
        bibliography["selected"] = inspect_bbl(candidates[0])
        bibliography["status"] = "existing-bbl-available"
    return main


def _layout_inventory_map(entries):
    if not isinstance(entries, list):
        raise ValueError("resolved-layout complete project inventory is required")
    result = {}
    for entry in entries:
        name = entry.get("path") if isinstance(entry, dict) else None
        path = PurePosixPath(name) if isinstance(name, str) else None
        digest = entry.get("sha256") if isinstance(entry, dict) else None
        if (not path or not path.parts or path.is_absolute() or ".." in path.parts or "\\" in name
                or path.as_posix() != name or name in result
                or not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest)):
            raise ValueError("invalid or duplicate resolved-layout project inventory entry")
        result[name] = digest
    return result


def prepare_resolved_layout(project, main, conversion_main, identity, tree, input_record, destination):
    """Rebind only a documented authoritative-BBL derived copy, never source TeX.

    The original sidecar and staged input remain immutable evidence. Every
    namespace entry is bound, so newly added class/package shadows invalidate
    old metadata even when yesterday's recorder dependencies still match.
    """
    project, main, conversion_main = map(lambda path: Path(path).resolve(), (project, main, conversion_main))
    metadata_path = Path(identity["path"])
    if sha(metadata_path) != identity["sha256"]:
        raise ValueError("resolved-layout metadata changed after reference compilation")
    metadata = json.loads(metadata_path.read_text())
    source = metadata.get("source", {})
    original = _layout_inventory_map(source.get("project_files"))
    staged = _layout_inventory_map(tree["files"])
    if original != staged or snapshot(project) != tree:
        raise ValueError("resolved-layout original complete inventory does not match staged source tree")
    relative_main = main.relative_to(project).as_posix()
    if source.get("main_relative") != relative_main or source.get("main_sha256") != staged.get(relative_main):
        raise ValueError("resolved-layout main identity does not match the staged main source")
    inputs = _layout_inventory_map(source.get("inputs"))
    if any(staged.get(name) != digest for name, digest in inputs.items()):
        raise ValueError("resolved-layout actual inputs do not match original complete inventory")
    if conversion_main == main:
        return {"metadata": identity, "original_metadata": identity, "rebinding": None}
    if input_record.get("kind") != "derived-project":
        raise ValueError("resolved-layout rebinding requires a documented derived project")
    derived_root = Path(input_record["project"]).resolve()
    if conversion_main != derived_root / relative_main:
        raise ValueError("derived main changed identity during resolved-layout rebinding")
    derived_tree = snapshot(derived_root)
    if derived_tree != input_record.get("tree"):
        raise ValueError("derived project changed after native bibliography preparation")
    derived = _layout_inventory_map(derived_tree["files"])
    bibliography = input_record.get("bibliography", {})
    if bibliography.get("status") != "reference-bbl-injected":
        raise ValueError("only authoritative reference bibliography changes may rebind evaluated layout")
    sources = bibliography.get("sources", [{"injected": bibliography["injected"],
                                              "source": bibliography["source"]}])
    injected_paths = set()
    for item in sources:
        injected = item["injected"]
        injected_path = Path(injected["path"]).resolve().relative_to(derived_root).as_posix()
        if (not injected_path.endswith(".bbl") or derived.get(injected_path) != injected["sha256"]
                or injected["sha256"] != item["source"]["sha256"]):
            raise ValueError("derived bibliography does not match its authoritative reference identity")
        injected_paths.add(injected_path)
    excluded = set()
    for item in bibliography.get("excluded_bbls", []):
        name = item["relative_path"]
        if not name.endswith(".bbl") or staged.get(name) != item.get("sha256"):
            raise ValueError("only recorded regular original .bbl files may be excluded during rebinding")
        excluded.add(name)
        if name not in injected_paths and name in derived:
            raise ValueError("excluded bibliography unexpectedly remains in derived source")
    changed = {name for name in set(staged) | set(derived) if staged.get(name) != derived.get(name)}
    if changed - (excluded | injected_paths):
        raise ValueError("unrelated source changes cannot rebind evaluated layout metadata")
    changes = [{"path": name, "before_sha256": staged.get(name), "after_sha256": derived.get(name)}
               for name in sorted(changed)]
    changed_inputs = [{"path": name, "before_sha256": digest, "after_sha256": derived.get(name)}
                      for name, digest in inputs.items() if derived.get(name) != digest]
    rebound = {**metadata, "source": {**source,
               "project_files": [{"path": name, "sha256": digest} for name, digest in sorted(derived.items())],
               "inputs": [{"path": name, "sha256": derived[name]} for name in sorted(inputs) if name in derived]},
               "rebinding": {"kind": "authoritative-reference-bibliography-derived-project",
                   "original_metadata": identity, "original_tree_sha256": tree["tree_sha256"],
                   "derived_tree_sha256": derived_tree["tree_sha256"],
                   "allowed_bibliography_changes": changes, "changed_actual_inputs": changed_inputs}}
    write_json(destination, rebound)
    return {"metadata": file_info(destination), "original_metadata": identity, "rebinding": rebound["rebinding"]}


def renderer_command(args):
    if args.renderer_command:
        command = json.loads(args.renderer_command)
        if not isinstance(command, list) or not command or any(not isinstance(x, str) for x in command):
            raise ValueError("renderer command must be a JSON array of argument strings")
        label = args.renderer_label or "external-unverified"
    else:
        command = [sys.executable, str(APP_DIR / "export_wps_pdf.py"), "{input}", "{output}", "--timeout", str(args.timeout), "--report", "{report}"]
        label = "wps-macos-native-ui"
    if not any("{input}" in x for x in command) or not any("{output}" in x for x in command):
        raise ValueError("renderer argv requires {input} and {output}")
    return {"label": label, "argv_template": command, "provenance": "target-adapter-report-required" if not args.renderer_command else "user-configured-external-command"}


def write_progress(path, result, current_stage=None, completed=False):
    """Publish only JSON-safe stage state, never a partially built result."""
    if path is None:
        return
    value = {"schema_version": 1, "id": result["id"], "updated_at": now(),
             "current_stage": current_stage, "status": "completed" if completed else "running",
             "stages": {name: {key: value for key, value in state.items()
                               if key in ("status", "seconds", "error", "reason")}
                        for name, state in result["stages"].items()}}
    if completed:
        value["finished_at"] = result.get("finished_at")
    write_json(path, value)


def stage(result, name, operation, progress_path=None):
    start = time.monotonic()
    result["stages"][name] = {"status": "running"}
    write_progress(progress_path, result, name)
    try:
        value = operation()
        result["stages"][name] = {"status": "passed", "seconds": round(time.monotonic() - start, 3), "result": value}
        return value
    except PipelineInterrupted as error:
        result["stages"][name] = {"status": "interrupted", "seconds": round(time.monotonic() - start, 3), "error": str(error)}
        raise
    except Exception as error:
        result["stages"][name] = {"status": "failed", "seconds": round(time.monotonic() - start, 3), "error": f"{type(error).__name__}: {error}"}
        return None
    finally:
        write_progress(progress_path, result)


def validate_review(review, identities):
    empty = {"status": "unreviewed", "repair_needed": None, "minutes": None, "reviewer": None, "notes": ""}
    if not review or review.get("status") == "unreviewed":
        return empty
    if review.get("status") != "reviewed" or type(review.get("repair_needed")) is not bool or not isinstance(review.get("reviewer"), str) or not review["reviewer"].strip():
        raise ValueError("reviewed record requires named reviewer and boolean repair_needed")
    if review.get("inputs") != identities:
        raise ValueError("manual review does not match these exact input/DOCX/PDF hashes")
    minutes = review.get("minutes")
    if minutes is not None and (not isinstance(minutes, (int, float)) or isinstance(minutes, bool) or not math.isfinite(minutes) or minutes < 0):
        raise ValueError("review minutes must be non-negative or null")
    return {**empty, **review}


def run_project(source, out, args, case=None, manual=None, exposure=None):
    case, out = case or {}, Path(out).resolve()
    if Path(source).is_dir() and out.is_relative_to(Path(source).resolve()):
        raise ValueError("output must be outside input project")
    out.mkdir(parents=True, exist_ok=False)
    result = {"schema_version": 1, "id": case.get("id", "project"), "started_at": now(), "mode": args.mode, "source": str(Path(source).resolve()), "stages": {n: {"status": "not_run"} for n in STAGES}, "exposure": exposure, "manual_review": {"status": "unreviewed", "repair_needed": None, "minutes": None}, "acceptance": {"passed": False, "machine_passed": False}}
    write_progress(out / "progress.json", result)
    try:
        _run_project(source, out, args, case, manual, result)
    except PipelineInterrupted as error:
        result["pipeline_error"] = str(error)
        result["interrupted"] = True
        result["acceptance"] = {"passed": False, "machine_passed": False}
        raise
    except Exception as error:
        result["pipeline_error"] = f"{type(error).__name__}: {error}"
        result["acceptance"] = {"passed": False, "machine_passed": False}
    finally:
        for name in STAGES:
            if result["stages"][name]["status"] == "not_run":
                result["stages"][name] = {"status": "skipped", "reason": "required upstream artifact unavailable"}
        result["finished_at"] = now()
        write_json(out / "result.json", result)
        write_progress(out / "progress.json", result, completed=True)
    return result


def validate_receipt(path, docx, exported, native_wps):
    if not path.is_file():
        return {"verified": False, "reason": "renderer did not provide an application receipt"}
    receipt = json.loads(path.read_text())
    app = receipt.get("application", {})
    valid = (receipt.get("schema_version") == 1 and receipt.get("status") == "passed"
             and receipt.get("method") in ("native-ui-export", "native-api-export")
             and bool(app.get("bundle_id")) and bool(app.get("version"))
             and receipt.get("input", {}).get("sha256") == sha(docx)
             and receipt.get("output", {}).get("sha256") == sha(exported)
             and receipt.get("output", {}).get("pages") == pdf_info(exported)["pages"])
    if native_wps:
        valid = valid and app.get("bundle_id") == "com.kingsoft.wpsoffice.mac"
    if not valid:
        raise ValueError("renderer receipt does not bind this input/output and target application")
    return {"verified": True, "receipt": file_info(path), "application": app, "method": receipt["method"], "trust": "local adapter report; not cryptographic attestation of the desktop application"}


def freeze_tooling(args, identity):
    args.converter_sha256 = identity["converter"].get("sha256")
    args.frozen_tooling = [identity[key] for key in ("runner", "verifier") if key in identity]
    args.frozen_tooling += list(identity.get("supporting_scripts", {}).values())


def assert_frozen_tooling(args):
    for item in getattr(args, "frozen_tooling", []):
        if sha(item["path"]) != item["sha256"]:
            raise ValueError(f"evaluation script changed during this frozen run: {item['path']}")


FONT_OPTIONS = ("main_font", "cjk_main_font", "cjk_sans_font", "cjk_mono_font", "mono_font")
MATH_SYMBOL_OPTIONS = {"math_bold_style": ("tex", "iso"),
                       "math_sans_style": ("upright", "italic")}


def target_font_overrides(args):
    fonts = {}
    for name in FONT_OPTIONS:
        value = getattr(args, name, None)
        if value is not None:
            if not value.strip():
                raise ValueError(f"--{name.replace('_', '-')} must be a nonempty font family")
            fonts[name] = value.strip()
    return fonts


def math_symbol_overrides(args):
    choices = {}
    for name, allowed in MATH_SYMBOL_OPTIONS.items():
        value = getattr(args, name, None)
        if value is not None:
            if value not in allowed:
                raise ValueError(f"--{name.replace('_', '-')}: choose from {', '.join(allowed)}")
            choices[name] = value
    return choices


def _run_project(source, out, args, case, manual, result):
    assert_frozen_tooling(args)
    def run_stage(name, operation):
        return stage(result, name, operation, progress_path=out / "progress.json")
    project = out / "project"
    prepared = run_stage("prepare", lambda: prepare(source, project, case.get("main") or args.main, case.get("frozen_input")))
    if prepared:
        main, tree = prepared
        result["stages"]["prepare"]["result"] = {"main": main.relative_to(project).as_posix(), **tree}
        result["input_tree_sha256"] = tree["tree_sha256"]
        engine = case.get("engine") or args.engine or choose_engine(main)
        if case.get("reference_pdf"):
            def copy_reference():
                source_ref = ROOT / case["reference_pdf"]
                if not case.get("reference_sha256") or sha(source_ref) != case["reference_sha256"]:
                    raise ValueError("provided reference requires matching reference_sha256")
                shutil.copyfile(source_ref, out / "reference.pdf")
                return {"provided_reference": True, "pdf": pdf_info(out / "reference.pdf")}
            reference = run_stage("reference", copy_reference)
        else:
            reference = run_stage("reference", lambda: compile_reference(project, main, out / "reference-build", engine, args.timeout))
        ref_pdf = Path(reference["pdf"]["path"]) if reference else None
        docx, report, exported = out / "converted.docx", out / "conversion-report.json", out / "target-export.pdf"
        def convert():
            expected = getattr(args, "converter_sha256", None)
            if args.mode == "native" and expected and sha(args.converter) != expected:
                raise ValueError("converter binary changed since the run was frozen")
            conversion_main = main
            if args.mode == "native":
                input_record = result["conversion_input"] = {}
                conversion_main = prepare_native_input(
                    project, main, out / "reference-build", out / "conversion-project",
                    reference, tree, input_record)
                command = [args.converter, "convert", conversion_main, "-o", docx, "--report", report]
                font_overrides = target_font_overrides(args)
                input_record["font_overrides"] = font_overrides
                for name, family in font_overrides.items():
                    command += ["--" + name.replace("_", "-"), family]
                symbol_overrides = math_symbol_overrides(args)
                input_record["math_symbol_overrides"] = symbol_overrides
                for name, value in symbol_overrides.items():
                    command += ["--" + name.replace("_", "-"), value]
                if getattr(args, "lang", None):
                    command += ["--lang", args.lang]
                    input_record["language_override"] = args.lang
                layout = (reference or {}).get("resolved_layout", {})
                if layout.get("status") == "collected":
                    metadata = layout["metadata"]
                    input_record["resolved_layout"] = {"status": "validating", "original_metadata": metadata,
                                                        "converter_confirmed": False}
                    prepared_layout = prepare_resolved_layout(project, main, conversion_main, metadata,
                        tree, input_record, out / "conversion-resolved-layout.json")
                    command += ["--resolved-layout", prepared_layout["metadata"]["path"]]
                    input_record["resolved_layout"].update({"status": "provided", **prepared_layout})
                else:
                    input_record["resolved_layout"] = {
                        "status": "static-fallback", "converter_confirmed": False,
                        "reason": layout.get("error") or
                            ("provided reference PDF has no evaluated TeX layout provenance"
                             if (reference or {}).get("provided_reference") else
                             "reference build did not provide evaluated layout metadata")}
            else:
                if not ref_pdf:
                    raise ValueError("pdf-layout mode requires successful reference build")
                command = [sys.executable, APP_DIR / "pdf_to_positioned_docx.py", ref_pdf, docx, "--report", report, "--layout-profile", args.layout_profile, "--work-dir", out / "pdf-layout-build"]
                if args.pdftoppm:
                    command += ["--pdftoppm", args.pdftoppm]
            env = evaluation_environment()
            try:
                process = run_process(command, conversion_main.parent, out / "convert.log", args.timeout, env)
            finally:
                if args.mode == "native":
                    input_record["source_unchanged_after_conversion"] = snapshot(project) == tree
                    if not input_record["source_unchanged_after_conversion"]:
                        raise ValueError("converter modified the original staged input tree")
            if args.mode == "native" and expected and sha(args.converter) != expected:
                raise ValueError("converter binary changed during conversion")
            if not docx.is_file() or not report.is_file():
                raise ValueError("converter did not create DOCX and report")
            if args.mode == "native" and input_record["resolved_layout"]["status"] == "provided":
                entries = json.loads(report.read_text())["entries"]
                confirmed = any(entry.get("construct") == "resolved-layout" and
                                entry.get("message", "").startswith("used validated TeX layout")
                                for entry in entries)
                input_record["resolved_layout"]["converter_confirmed"] = confirmed
                if not confirmed:
                    raise ValueError("converter did not confirm use of validated resolved-layout metadata")
            if args.mode == "native" and input_record["bibliography"]["status"] == "reference-bbl-injected":
                entries = json.loads(report.read_text())["entries"]
                bibliography = input_record["bibliography"]
                messages = {entry.get("message") for entry in entries
                            if entry.get("construct") == r"\bibliography"}
                sources = bibliography.get("sources", [{"relative_path": main.stem + ".bbl"}])
                confirmations = []
                for source in sources:
                    stem = Path(source["relative_path"]).stem
                    if stem == main.stem:
                        expected = "used the .bbl (formatted .bst output)"
                    else:
                        scope = stem[len(main.stem) + 1:] if stem.startswith(main.stem + "-appendix-") else stem
                        expected = f"used independent .bbl for scope {scope}"
                    confirmations.append({"relative_path": source["relative_path"],
                                          "converter_confirmed": expected in messages})
                bibliography["source_confirmations"] = confirmations
                confirmed = all(item["converter_confirmed"] for item in confirmations)
                input_record["bibliography"]["converter_confirmed"] = confirmed
                if not confirmed:
                    raise ValueError("converter did not confirm use of the injected reference bibliography")
            return {"process": process, "docx": file_info(docx), "report": file_info(report)}
        converted = run_stage("convert", convert)
        rendered = None
        if converted:
            def render():
                receipt = out / "renderer-report.json"
                renderer = renderer_command(args)
                replacements = {"{input}": str(docx), "{output}": str(exported),
                                "{report}": str(receipt)}
                command = []
                for token in renderer["argv_template"]:
                    for key, value in replacements.items():
                        token = token.replace(key, value)
                    command.append(token)
                before = sha(docx)
                process = run_process(command, out, out / "render.log", args.timeout + 15)
                if sha(docx) != before:
                    raise ValueError("renderer modified input DOCX")
                pdf = pdf_info(exported)
                evidence = validate_receipt(receipt, docx, exported, not args.renderer_command)
                rendered_pdf = {"renderer": renderer, "process": process, "pdf": pdf, "target_evidence": evidence}
                if not args.renderer_command and rendered_pdf["target_evidence"]["verified"]:
                    searchable = out / "target-searchable.pdf"
                    try:
                        from wps_math_pdf import write_searchable_copy

                        recovered = write_searchable_copy(exported, searchable)
                        if recovered:
                            rendered_pdf["searchable_pdf"] = {**file_info(searchable), "recovered_mappings": recovered}
                    except Exception as error:
                        rendered_pdf["searchable_pdf_error"] = f"{type(error).__name__}: {error}"
                return rendered_pdf
            rendered = run_stage("render", render)
        verified = None
        if reference and rendered:
            def verify():
                command = [sys.executable, APP_DIR / "verify_pdf_replica.py", ref_pdf, docx, exported, "--work-dir", out / "comparison", "--report", out / "acceptance-report.json"]
                if args.mode == "native":
                    command += ["--native-semantic-text"]
                if args.pdftoppm:
                    command += ["--pdftoppm", args.pdftoppm]
                process = run_process(command, out, out / "verify.log", args.timeout, allowed=(0, 1))
                acceptance = json.loads((out / "acceptance-report.json").read_text())
                return {"process": process, "report": file_info(out / "acceptance-report.json"), "passed": acceptance["passed"], "checks": acceptance["checks"], "mean_ink_f1": acceptance["mean_ink_f1"]}
            verified = run_stage("verify", verify)
        if converted:
            def metrics():
                from blind_metrics import summarize_conversion
                value = summarize_conversion(report, docx, ref_pdf) if args.mode == "native" else {"schema_version": 1, "mode": "pdf-layout", "conversion": json.loads(report.read_text()), "limitations": ["No native semantic formulas/tables or automatic reflow."]}
                write_json(out / "metrics.json", value)
                return value
            result["metrics"] = run_stage("metrics", metrics)
        identities = {"input_tree_sha256": tree["tree_sha256"], "docx_sha256": sha(docx) if docx.exists() else None, "reference_pdf_sha256": sha(ref_pdf) if ref_pdf else None, "exported_pdf_sha256": sha(exported) if exported.exists() else None}
        assert_frozen_tooling(args)
        result["toolchain_integrity"] = {"verified": bool(getattr(args, "frozen_tooling", [])), "checked_at": now()}
        try:
            result["manual_review"] = validate_review(manual, identities)
        except ValueError as error:
            result["manual_review_error"] = str(error)
        result["review_template"] = {"status": "unreviewed", "repair_needed": None, "minutes": None, "reviewer": None, "notes": "", "inputs": identities}
        machine = bool(verified and verified["passed"] and rendered["target_evidence"]["verified"] and all(result["stages"][n]["status"] == "passed" for n in STAGES))
        # Semantic degradation cannot be rescued by visual similarity.
        if args.mode == "native" and result.get("metrics"):
            converted_metrics = result["metrics"]["conversion"]
            cov, counts = converted_metrics["coverage"], converted_metrics["entry_counts"]
            degraded = bool(cov.get("math_raw", 0) or cov.get("math_image", 0) or counts["warning"] or counts["error"])
            result["acceptance"]["reported_semantic_degradation"] = degraded
            machine = machine and not degraded
        result["acceptance"]["machine_passed"] = machine
        result["acceptance"]["passed"] = False if not machine else (not result["manual_review"]["repair_needed"] if result["manual_review"]["status"] == "reviewed" and "manual_review_error" not in result else None)


def provenance(args):
    def git(*argv):
        return subprocess.run(["git", *argv], cwd=ROOT, capture_output=True).stdout
    converter = Path(args.converter).resolve()
    versions = {}
    for package in ("fonttools", "lxml", "numpy", "pdfplumber", "Pillow", "pypdf"):
        try:
            versions[package] = importlib.metadata.version(package)
        except importlib.metadata.PackageNotFoundError:
            versions[package] = None
    tool_versions = {}
    for tool in ("pdflatex", "xelatex", "lualatex", "bibtex", "biber", "makeindex", "makeglossaries", "epstopdf", "gs"):
        executable = shutil.which(tool)
        if executable:
            try:
                process = subprocess.run([executable, "--version"], capture_output=True, text=True, timeout=5)
                tool_versions[tool] = {"path": executable, "version": process.stdout.splitlines()[0] if process.stdout else None, "exit_code": process.returncode}
            except (OSError, subprocess.TimeoutExpired) as error:
                tool_versions[tool] = {"path": executable, "error": str(error)}
        else:
            tool_versions[tool] = None
    return {"created_at": now(), "python": sys.version, "platform": platform.platform(), "python_packages": versions, "tex_tools": tool_versions, "date_policy": {"SOURCE_DATE_EPOCH": SOURCE_DATE_EPOCH, "FORCE_SOURCE_DATE": "1", "TZ": "UTC"}, "git_head": git("rev-parse", "HEAD").decode().strip(), "git_status": git("status", "--short").decode(), "tracked_diff_sha256": hashlib.sha256(git("diff", "HEAD")).hexdigest(), "converter": file_info(converter) if converter.is_file() else {"path": str(converter), "missing": True}, "runner": file_info(Path(__file__)), "verifier": file_info(APP_DIR / "verify_pdf_replica.py"), "supporting_scripts": {name: file_info(APP_DIR / name) for name in ("blind_metrics.py", "docx_crossrefs.py", "docx_page_fields.py", "export_wps_pdf.py", "export_wps_pdf_macos.py", "resolved_layout.py", "heading_layout.py", "wps_quality_pixels.py", "wps_math_pdf.py", "wps_quality_capture.swift", "assets/wps-quality/high-12.1.29697-dark-2x.png", "assets/wps-quality/high-12.1.29697-dark-2x.json", "assets/wps-quality/high-12.1.29697-light-2x.png", "assets/wps-quality/high-12.1.29697-light-2x.json") if (APP_DIR / name).is_file()}, "renderer": renderer_command(args), "mode": args.mode, "layout_profile": args.layout_profile, "font_overrides": target_font_overrides(args), "language_override": getattr(args, "lang", None), "scope": "Trusted local projects through CLI or loopback-only workbench; no hostile-TeX sandbox or automatic engine repair."}


@contextmanager
def corpus_lock(path):
    try:
        descriptor = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    except FileExistsError:
        raise ValueError(f"corpus evaluation already locked: {path}; inspect owner before removing stale lock")
    try:
        os.write(descriptor, json.dumps({"pid": os.getpid(), "at": now()}).encode())
        os.close(descriptor)
        yield
    finally:
        Path(path).unlink(missing_ok=True)


def validate_manifest(manifest):
    if manifest.get("schema_version") != 1 or not manifest.get("cases") or not manifest.get("frozen_at"):
        raise ValueError("nonempty version-1 corpus frozen before conversion required")
    frozen_at = datetime.fromisoformat(manifest["frozen_at"].replace("Z", "+00:00"))
    if frozen_at.tzinfo is None or frozen_at > datetime.now(timezone.utc):
        raise ValueError("corpus freeze must be a timezone-aware past timestamp")
    ids = [case["id"] for case in manifest["cases"]]
    if len(set(ids)) != len(ids) or any(not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", name) for name in ids):
        raise ValueError("case ids must be unique safe directory names")
    for case in manifest["cases"]:
        frozen, exposure = case.get("frozen_input", {}), case.get("exposure", {})
        files = frozen.get("files")
        if not files or not re.fullmatch(r"[0-9a-f]{64}", frozen.get("tree_sha256", "")):
            raise ValueError(f"{case['id']}: complete frozen input hashes required")
        if exposure.get("frozen_before_first_conversion") is not True:
            raise ValueError(f"{case['id']}: pre-conversion freeze declaration required")
        if case.get("engine") not in (None, "pdflatex", "xelatex", "lualatex"):
            raise ValueError(f"{case['id']}: unsupported TeX engine")
    trees = [case["frozen_input"]["tree_sha256"] for case in manifest["cases"]]
    if len(set(trees)) != len(trees):
        raise ValueError("duplicate frozen project trees cannot count as distinct blind cases")
    return ids


def batch(manifest_path, out, args):
    manifest_path = Path(manifest_path).resolve()
    (ROOT / "corpus").mkdir(exist_ok=True)
    with corpus_lock(ROOT / "corpus/.evaluation.lock"):
        return _batch(manifest_path, out, args)


def _batch(manifest_path, out, args):
    from blind_metrics import aggregate_cases
    manifest_path, out = Path(manifest_path).resolve(), Path(out).resolve()
    manifest = json.loads(manifest_path.read_text())
    ids = validate_manifest(manifest)
    out.mkdir(parents=True, exist_ok=False)
    identity = provenance(args)
    freeze_tooling(args, identity)
    write_json(out / "run-provenance.json", identity)
    shutil.copyfile(manifest_path, out / "frozen-manifest.json")
    reviews = json.loads(Path(args.manual_review).read_text()) if args.manual_review else {"cases": {}}
    ledger_path = ROOT / "corpus/exposure-ledger.json"
    ledger = json.loads(ledger_path.read_text()) if ledger_path.exists() else {"schema_version": 1, "events": []}
    results = []
    for case in manifest["cases"]:
        previous = [event for event in ledger["events"] if event.get("input_tree_sha256") == case["frozen_input"]["tree_sha256"] or (event.get("manifest_sha256") == sha(manifest_path) and event["id"] == case["id"])]
        eligible = not previous and not case.get("exposure", {}).get("debug_modified", True)
        exposure = {"blind_eligible_at_run_start": eligible, "absolute_unseen_claim": False, "reason": "first recorded run after freeze" if eligible else "previously exposed or not declared unmodified", "previous_events": len(previous)}
        ledger["events"].append({"id": case["id"], "input_tree_sha256": case["frozen_input"]["tree_sha256"], "at": now(), "run": str(out), "manifest_sha256": sha(manifest_path), "converter": identity["converter"], "exposure": exposure, "event": "evaluation_started"})
        write_json(ledger_path, ledger)
        print(f"[{case['id']}] starting ({'first blind run' if eligible else 'retest'})", flush=True)
        try:
            result = run_project(ROOT / case["project_path"], out / case["id"], args, case, reviews.get("cases", {}).get(case["id"]), exposure)
        except Exception as error:
            result = {"id": case["id"], "exposure": exposure, "stages": {n: {"status": "failed" if n == "prepare" else "skipped"} for n in STAGES}, "pipeline_error": f"{type(error).__name__}: {error}", "acceptance": {"passed": False, "machine_passed": False}, "manual_review": {"status": "unreviewed", "repair_needed": None}}
            write_json(out / case["id"] / "result.json", result)
        results.append(result)
        write_json(out / "batch-report.json", {"schema_version": 1, "corpus_id": manifest["corpus_id"], "manifest_sha256": sha(manifest_path), "planned_documents": len(ids), "complete": len(results) == len(ids), "mode": args.mode, "results": results, "aggregate": aggregate_cases(results)})
        print(f"[{case['id']}] machine={result['acceptance']['machine_passed']} accepted={result['acceptance']['passed']}", flush=True)
    write_json(out / "manual-review-template.json", {"schema_version": 1, "cases": {r["id"]: r.get("review_template", {"status": "unreviewed", "repair_needed": None}) for r in results}})
    return results


def adjudicate(run_dir, review_path):
    """Import review into an existing run, never rerendering/reconverting its artifacts."""
    from blind_metrics import aggregate_cases
    run_dir, review_path = Path(run_dir).resolve(), Path(review_path).resolve()
    reviews = json.loads(review_path.read_text())
    report_path = run_dir / "batch-report.json"
    report = json.loads(report_path.read_text()) if report_path.exists() else None
    case_paths = [run_dir / row["id"] / "result.json" for row in report["results"]] if report else [run_dir / "result/result.json"]
    results = []
    for path in case_paths:
        result = json.loads(path.read_text())
        review = reviews.get("cases", {}).get(result["id"])
        if review is not None:
            try:
                base = path.parent
                reference = result["stages"]["reference"].get("result", {}).get("pdf", {}).get("path")
                identities = {"input_tree_sha256": snapshot(base / "project")["tree_sha256"], "docx_sha256": sha(base / "converted.docx") if (base / "converted.docx").exists() else None, "reference_pdf_sha256": sha(reference) if reference else None, "exported_pdf_sha256": sha(base / "target-export.pdf") if (base / "target-export.pdf").exists() else None}
                if identities != result.get("review_template", {}).get("inputs"):
                    raise ValueError("stored run artifacts changed since evaluation")
                result["manual_review"] = validate_review(review, identities)
                result.pop("manual_review_error", None)
            except (ValueError, OSError, KeyError) as error:
                result["manual_review"] = {"status": "unreviewed", "repair_needed": None, "minutes": None}
                result["manual_review_error"] = str(error)
            machine = result["acceptance"]["machine_passed"]
            result["acceptance"]["passed"] = False if not machine else (not result["manual_review"]["repair_needed"] if result["manual_review"]["status"] == "reviewed" else None)
            result["review_import"] = {"at": now(), "source": file_info(review_path)}
            write_json(path, result)
        results.append(result)
    if report:
        report.update({"results": results, "aggregate": aggregate_cases(results), "reviewed_at": now()})
        write_json(report_path, report)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=("project", "batch", "review"))
    parser.add_argument("input", type=Path, help="complete directory/ZIP, or frozen corpus manifest")
    parser.add_argument("--out", type=Path, help="new run directory, never reused (not used with review)")
    parser.add_argument("--main", help="main .tex relative to project root; required if ambiguous")
    parser.add_argument("--reference-pdf", type=Path, help="use the supplied original PDF as the project comparison reference")
    parser.add_argument("--engine", choices=("pdflatex", "xelatex", "lualatex"))
    parser.add_argument("--converter", type=Path, default=ROOT / "target/debug/tex2word")
    parser.add_argument("--mode", choices=("native", "pdf-layout"), default="native")
    parser.add_argument("--layout-profile", choices=("portable", "wps-mac"), default="portable")
    for name in FONT_OPTIONS:
        parser.add_argument("--" + name.replace("_", "-"), help="explicit target font family override (native mode)")
    for name, choices in MATH_SYMBOL_OPTIONS.items():
        parser.add_argument("--" + name.replace("_", "-"), choices=choices,
                            help="explicit independent unicode-math symbol override (native mode); omitted peer uses TeX default")
    parser.add_argument("--lang", help="explicit target document language, e.g. ja-JP (native mode)")
    parser.add_argument("--renderer-command", help='JSON argv template containing {input}/{output}; no shell')
    parser.add_argument("--renderer-label", help="user-provided external renderer label")
    parser.add_argument("--pdftoppm", default=os.environ.get("PDFTOPPM") or shutil.which("pdftoppm"))
    parser.add_argument("--timeout", type=int, default=180, help="per-process timeout seconds")
    parser.add_argument("--manual-review", type=Path, help="review JSON bound to exact artifact hashes")
    args = parser.parse_args()
    if args.reference_pdf and args.kind != "project":
        parser.error("--reference-pdf requires project mode")
    try:
        fonts = target_font_overrides(args)
        symbols = math_symbol_overrides(args)
    except ValueError as error:
        parser.error(str(error))
    if args.mode != "native" and (fonts or args.lang):
        parser.error("font and language overrides require --mode native")
    if args.mode != "native" and symbols:
        parser.error("math symbol style overrides require --mode native")
    if args.timeout <= 0:
        parser.error("timeout must be positive")
    args.converter = args.converter.resolve()
    try:
        if args.kind == "review":
            if not args.manual_review or args.out:
                raise ValueError("review requires --manual-review and takes an existing run as input, without --out")
            results = adjudicate(args.input, args.manual_review)
            args.out = args.input
        elif not args.out:
            raise ValueError("project/batch requires --out")
        elif args.kind == "batch":
            results = batch(args.input, args.out, args)
        else:
            args.out = args.out.resolve()
            if args.input.is_dir() and args.out.is_relative_to(args.input.resolve()):
                raise ValueError("output must be outside input project")
            args.out.mkdir(parents=True, exist_ok=False)
            identity = provenance(args)
            freeze_tooling(args, identity)
            write_json(args.out / "run-provenance.json", identity)
            reviews = json.loads(args.manual_review.read_text()) if args.manual_review else {}
            case = None
            if args.reference_pdf:
                original_pdf = args.reference_pdf.resolve()
                case = {"reference_pdf": str(original_pdf), "reference_sha256": sha(original_pdf)}
            result = run_project(args.input, args.out / "result", args, case=case,
                                 manual=reviews.get("cases", {}).get("project"))
            write_json(args.out / "manual-review-template.json", {"schema_version": 1, "cases": {"project": result.get("review_template", {})}})
            results = [result]
        print(json.dumps({"documents": len(results), "machine_passed": sum(r["acceptance"]["machine_passed"] for r in results), "accepted": sum(r["acceptance"]["passed"] is True for r in results), "report_directory": str(args.out.resolve())}, ensure_ascii=False))
        return 0 if all(r["acceptance"]["passed"] is True for r in results) else 1
    except (ValueError, OSError, KeyError) as error:
        print(f"pipeline error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    try:
        with interruption_signals():
            exit_code = main()
    except PipelineInterrupted as error:
        print(str(error), file=sys.stderr)
        exit_code = 128 + error.signum
    raise SystemExit(exit_code)
