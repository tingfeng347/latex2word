"""Derive native converter inputs without altering the staged project or reference."""
import json
from pathlib import Path, PurePosixPath
import re
import shutil

from run_files import file_info, sha256, write_json
from .project import snapshot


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
    if sha256(metadata_path) != identity["sha256"]:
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
