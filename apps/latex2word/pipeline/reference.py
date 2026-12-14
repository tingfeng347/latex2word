"""Compile the reference PDF and track auxiliary inputs through convergence."""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil

import resolved_layout
from run_files import file_info, sha256, write_json
from .runtime import evaluation_environment, run_process

MAX_REFERENCE_PASSES = 8


def pdf_info(path):
    import pdfplumber
    with pdfplumber.open(path) as pdf:
        if not pdf.pages:
            raise ValueError("PDF has no pages")
        return {**file_info(path), "pages": len(pdf.pages)}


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
    return tuple((path.relative_to(build).as_posix(), sha256(path))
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
            signature = sha256(bcf)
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
            signature = tuple((relative, sha256(build / relative)) for relative in inputs)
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
