"""Audit local Word bookmark references without updating or flattening fields.

This checks target existence and unambiguous bookmark identities, not the
correctness of cached numbers, page numbers, or LaTeX label attachment.
"""

from __future__ import annotations

from collections import Counter, defaultdict
import re


W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
TOKENS = re.compile(r'"((?:[^"\\]|\\.)*)"|([^\s"]+)')
NESTED = "\ufff0nested-field\ufff1"


def cross_reference_integrity(stories: dict) -> dict:
    """Read simple/complex fields and local hyperlink anchors in story roots.

    A field stack keeps nested instructions separate; adjacent instrText runs
    of the same instruction are joined without injecting whitespace. External
    HYPERLINK fields are counted separately, since their fragment belongs to
    another document. Deleted/moved-from revisions are not current references.
    """
    bookmarks = defaultdict(list)
    references, malformed_bookmarks, malformed_fields, unresolved_fields = [], [], [], []
    skipped_external = 0
    other_fields = Counter()

    def field(code, part):
        nonlocal skipped_external
        tokens, last, invalid_lexical = [], 0, False
        for match in TOKENS.finditer(code):
            invalid_lexical |= bool(code[last:match.start()].strip())
            tokens.append(match.group(1) if match.group(1) is not None else match.group(2))
            last = match.end()
        invalid_lexical |= bool(code[last:].strip())
        if not tokens:
            return
        kind = tokens[0].upper()
        if kind in {"REF", "PAGEREF", "NOTEREF", "HYPERLINK"} and invalid_lexical:
            malformed_fields.append({"part": part, "instruction": code,
                                     "reason": "unclosed or invalid quoted field argument"})
            return
        if kind in {"REF", "PAGEREF", "NOTEREF"}:
            if len(tokens) < 2 or not tokens[1] or tokens[1].startswith("\\"):
                malformed_fields.append({"part": part, "instruction": code,
                                         "reason": "missing bookmark argument"})
            elif NESTED in tokens[1]:
                unresolved_fields.append({"part": part, "instruction": code,
                                          "reason": "bookmark argument requires nested field evaluation"})
            else:
                references.append({"part": part, "kind": kind, "target": tokens[1],
                                   "instruction": code})
        elif kind == "HYPERLINK":
            # HYPERLINK [external-address] \l bookmark. Only an omitted or
            # empty address denotes a local target checked by this module.
            args, addresses, local_targets, index = tokens[1:], [], [], 0
            while index < len(args):
                arg = args[index]
                if arg.lower() in {r"\l", r"\o", r"\t", r"\*"}:
                    if index + 1 >= len(args):
                        malformed_fields.append({"part": part, "instruction": code,
                                                 "reason": "hyperlink switch lacks argument"})
                        return
                    if arg.lower() == r"\l":
                        local_targets.append(args[index + 1])
                    index += 2
                elif arg.lower() in {r"\m", r"\n"}:
                    index += 1
                elif arg.startswith("\\"):
                    unresolved_fields.append({"part": part, "instruction": code,
                                              "reason": "unsupported hyperlink switch"})
                    return
                else:
                    addresses.append(arg)
                    index += 1
            if any(NESTED in address for address in addresses):
                unresolved_fields.append({"part": part, "instruction": code,
                                          "reason": "hyperlink address requires nested field evaluation"})
                return
            if any(addresses):
                skipped_external += 1
                return
            if local_targets:
                if len(local_targets) != 1 or not local_targets[0]:
                    malformed_fields.append({"part": part, "instruction": code,
                                             "reason": "missing or ambiguous hyperlink anchor"})
                elif NESTED in local_targets[0]:
                    unresolved_fields.append({"part": part, "instruction": code,
                                              "reason": "hyperlink anchor requires nested field evaluation"})
                else:
                    references.append({"part": part, "kind": kind, "target": local_targets[0],
                                       "instruction": code})
        else:
            other_fields[kind] += 1

    for part, root in sorted(stories.items()):
        starts, ends = defaultdict(list), defaultdict(list)
        stack = []
        for index, element in enumerate(root.iter()):
            if any(parent.tag in {W + "del", W + "moveFrom"} for parent in element.iterancestors()):
                continue
            if element.tag == W + "bookmarkStart":
                name, identity = element.get(W + "name"), element.get(W + "id")
                starts[identity].append(index)
                if not name or identity is None:
                    malformed_bookmarks.append({"part": part, "id": identity, "name": name,
                                                "reason": "bookmark start lacks name or id"})
                if name:
                    bookmarks[name].append({"part": part, "id": identity})
            elif element.tag == W + "bookmarkEnd":
                ends[element.get(W + "id")].append(index)
            elif element.tag == W + "fldSimple":
                if stack and not stack[-1]["separated"]:
                    stack[-1]["code"].append(NESTED)
                field(element.get(W + "instr", ""), part)
            elif element.tag == W + "fldChar":
                kind = element.get(W + "fldCharType")
                if kind == "begin":
                    if stack and not stack[-1]["separated"]:
                        stack[-1]["code"].append(NESTED)
                    stack.append({"code": [], "separated": False})
                elif kind == "separate" and stack and not stack[-1]["separated"]:
                    stack[-1]["separated"] = True
                elif kind == "end" and stack:
                    current = stack.pop()
                    field("".join(current["code"]), part)
                else:
                    malformed_fields.append({"part": part, "reason": "unmatched field boundary",
                                             "boundary": kind})
            elif element.tag == W + "instrText" and stack and not stack[-1]["separated"]:
                stack[-1]["code"].append(element.text or "")
            elif element.tag == W + "hyperlink":
                anchor = element.get(W + "anchor")
                if element.get(R + "id"):
                    skipped_external += 1
                elif anchor:
                    references.append({"part": part, "kind": "hyperlink", "target": anchor})
        for unfinished in stack:
            malformed_fields.append({"part": part, "reason": "unclosed complex field",
                                     "instruction": "".join(unfinished["code"])})
        for identity in sorted(starts.keys() | ends.keys(), key=str):
            begin, end = starts[identity], ends[identity]
            if identity is None or len(begin) != 1 or len(end) != 1 or begin[0] >= end[0]:
                malformed_bookmarks.append({"part": part, "id": identity,
                                            "starts": len(begin), "ends": len(end),
                                            "reason": "bookmark must have one start followed by one end"})
    duplicate_names = sorted(name for name, entries in bookmarks.items() if len(entries) > 1)
    missing = [ref for ref in references if ref["target"] not in bookmarks]
    ambiguous = [ref for ref in references if len(bookmarks.get(ref["target"], [])) > 1]
    return {
        "scope": "Local REF/PAGEREF/NOTEREF fields and hyperlink anchors across supplied Word stories;"
                 " does not certify label attachment, cached values, page numbers, or external targets",
        "parts": sorted(stories),
        "bookmarks_total": sum(map(len, bookmarks.values())),
        "references_total": len(references),
        "references": references,
        "missing_targets": missing,
        "ambiguous_targets": ambiguous,
        "duplicate_bookmark_names": duplicate_names,
        "malformed_bookmarks": malformed_bookmarks,
        "malformed_fields": malformed_fields,
        "unresolved_fields": unresolved_fields,
        "skipped_external_hyperlinks": skipped_external,
        "other_field_types": dict(sorted(other_fields.items())),
        "passed": not (missing or ambiguous or duplicate_names or malformed_bookmarks or malformed_fields or unresolved_fields),
    }
