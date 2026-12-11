"""Direct UTF-8 main-file section owners; generated headings stay unbound."""
import re
from pathlib import Path

MARKER = "texTwoWordHeadingOwner"
ROLES = ("section", "subsection", "subsubsection")


def _command(source, pos):
    match = re.match(r"\\([A-Za-z@]+|.)", source[pos:], re.S)
    return (match.group(1), pos + match.end()) if match else ("", pos + 1)


def _space(source, pos):
    while pos < len(source):
        if source[pos] in " \t\n\r\f\v":
            pos += 1
        elif source[pos] == "%":
            end = source.find("\n", pos)
            pos = len(source) if end < 0 else end + 1
        else:
            break
    return pos


def _group(source, pos, opening="{", closing="}"):
    if pos >= len(source) or source[pos] != opening:
        raise ValueError("unbalanced source heading argument")
    depth, start = 1, pos + 1
    pos += 1
    while pos < len(source):
        if source[pos] == "\\":
            _, pos = _command(source, pos)
        elif source[pos] == "%":
            end = source.find("\n", pos)
            pos = len(source) if end < 0 else end + 1
        elif source[pos] == opening:
            depth += 1
            pos += 1
        elif source[pos] == closing:
            depth -= 1
            if not depth:
                return source[start:pos], pos + 1
            pos += 1
        else:
            pos += 1
    raise ValueError("unbalanced source heading argument")


def source_owners(source, relative, digest):
    if "\\" + MARKER in source:
        raise ValueError("reserved source heading marker already present")
    owners, pos, body = [], 0, False
    while pos < len(source):
        if source[pos] == "%":
            end = source.find("\n", pos)
            pos = len(source) if end < 0 else end + 1
            continue
        if source[pos] != "\\":
            pos += 1
            continue
        start = pos
        name, pos = _command(source, pos)
        if name in ("par", "newpage", "clearpage", "small", "footnotesize", "normalsize", "large",
                    "Large", "LARGE", "huge", "Huge", "bfseries", "mdseries", "itshape", "upshape"):
            continue
        if name.startswith("if") or name in ("else", "fi", "catcode", "csname", "endcsname", "MakeShortVerb"):
            raise ValueError("conditional or dynamic tokenization prevents direct heading owner proof")
        if name == "verb":
            if pos < len(source) and source[pos] == "*":
                pos += 1
            if pos < len(source):
                end = source.find(source[pos], pos + 1)
                pos = len(source) if end < 0 else end + 1
            continue
        if name in ("begin", "end"):
            environment, pos = _group(source, _space(source, pos))
            if environment == "document":
                body = name == "begin"
            elif name == "begin":
                close = source.find("\\end{" + environment + "}", pos)
                if close < 0:
                    raise ValueError("unclosed environment prevents heading owner proof")
                pos = close + len("\\end{" + environment + "}")
            continue
        if name in ("def", "gdef", "edef", "xdef", "newcommand", "renewcommand", "providecommand",
                    "DeclareRobustCommand", "newenvironment", "renewenvironment"):
            pos = _space(source, pos)
            if pos < len(source) and source[pos] == "*":
                pos = _space(source, pos + 1)
            if pos < len(source) and source[pos] == "\\":
                _, pos = _command(source, pos)
            elif pos < len(source) and source[pos] == "{":
                _, pos = _group(source, pos)
            while pos < len(source) and source[pos] != "{":
                if source[pos] == "[":
                    _, pos = _group(source, pos, "[", "]")
                else:
                    pos += 1
            if pos < len(source):
                _, pos = _group(source, pos)
            if name in ("newenvironment", "renewenvironment"):
                pos = _space(source, pos)
                _, pos = _group(source, pos)
            continue
        if body and name in ROLES:
            pos = _space(source, pos)
            starred = pos < len(source) and source[pos] == "*"
            if starred:
                pos = _space(source, pos + 1)
            if pos < len(source) and source[pos] == "[":
                _, pos = _group(source, pos, "[", "]")
                pos = _space(source, pos)
            _, pos = _group(source, pos)
            byte_start = len(source[:start].encode("utf-8"))
            byte_end = len(source[:pos].encode("utf-8"))
            owners.append({"owner_id": f"h{digest[:16]}x{byte_start}x{byte_end}",
                           "path": relative, "source_sha256": digest,
                           "start": byte_start, "end": byte_end, "role": name, "starred": starred})
            continue
        # Other command arguments are opaque, including headings inside moving
        # arguments, formatting, write streams, and macro replacement text.
        arg = _space(source, pos)
        if arg < len(source) and source[arg] == "*":
            arg = _space(source, arg + 1)
        while arg < len(source) and source[arg] in "[{":
            _, pos = _group(source, arg, source[arg], "]" if source[arg] == "[" else "}")
            arg = _space(source, pos)
    return owners


def annotate(source, owners):
    data = source.encode("utf-8")
    for owner in reversed(owners):
        offset = owner["start"]
        data = data[:offset] + ("\\" + MARKER + "{" + owner["owner_id"] + "}").encode() + data[offset:]
    return data.decode("utf-8")


PREFIX = r"""
\makeatletter
\newwrite\lTwoWHeadingFile
\let\lTwoWKernelStart\@startsection
\let\lTwoWKernelSect\@sect
\let\lTwoWKernelSSect\@ssect
\let\lTwoWKernelXSect\@xsect
\def\lTwoWHyperSSect#1#2#3#4#5{%
  \Hy@MakeCurrentHrefAuto{section*}%
  \setlength{\Hy@SectionHShift}{#1}%
  \begingroup
    \toks@{\H@old@ssect{#1}{#2}{#3}{#4}}%
    \toks\tw@\expandafter{%
      \expandafter\Hy@SectionAnchorHref\expandafter{\@currentHref}%
      #5%
    }%
  \edef\x{\endgroup
    \the\toks@{\the\toks\tw@}%
  }\x
}
\def\lTwoWHyperSect#1#2#3#4#5#6[#7]#8{%
  \ifnum #2>\c@secnumdepth
    \expandafter\@firstoftwo
  \else
    \expandafter\@secondoftwo
  \fi
  {%
    \Hy@MakeCurrentHrefAuto{section*}%
    \setlength{\Hy@SectionHShift}{#3}%
    \begingroup
      \toks@{\H@old@sect{#1}{#2}{#3}{#4}{#5}{#6}[{#7}]}%
      \toks\tw@\expandafter{%
        \expandafter\Hy@SectionAnchorHref\expandafter{\@currentHref}%
        #8%
      }%
    \edef\x{\endgroup
      \the\toks@{\the\toks\tw@}%
    }\x
  }{%
    \H@old@sect{#1}{#2}{#3}{#4}{#5}{#6}[{#7}]{#8}%
  }%
}
\newif\iflTwoWHeadingSupported
\newif\iflTwoWHeadingHyper
\newif\iflTwoWHeadingNameRef
\def\lTwoWNameSect#1#2#3#4#5#6[#7]#8{%
   \setcounter{section@level}{#2}%
   \NR@gettitle{#7}%
   \NR@sect{#1}{#2}{#3}{#4}{#5}{#6}[{#7}]{\Sectionformat{#8}{#2}}%
 }
\def\lTwoWNameSSect#1#2#3#4#5{%
   \NR@gettitle{#5}%
   \NR@ssect{#1}{#2}{#3}{#4}{\Sectionformat{#5}{#1}}%
 }
\newif\iflTwoWHeadingPending
\def\lTwoWHeadingOwner{}
\def\texTwoWordHeadingOwner#1{\gdef\lTwoWHeadingOwner{#1}\global\lTwoWHeadingPendingtrue}
\def\lTwoWHeadingGlue#1{\immediate\write\lTwoWHeadingFile{#1_natural_sp=\number\@tempskipa}\immediate\write\lTwoWHeadingFile{#1_stretch_sp=\number\gluestretch\@tempskipa}\immediate\write\lTwoWHeadingFile{#1_stretch_order=\number\gluestretchorder\@tempskipa}\immediate\write\lTwoWHeadingFile{#1_shrink_sp=\number\glueshrink\@tempskipa}\immediate\write\lTwoWHeadingFile{#1_shrink_order=\number\glueshrinkorder\@tempskipa}}
\def\lTwoWHeadingBefore#1{\iflTwoWHeadingPending\immediate\write\lTwoWHeadingFile{starred=#1}\lTwoWHeadingGlue{before}\fi}
\def\lTwoWHeadingAfter{\iflTwoWHeadingPending\lTwoWHeadingGlue{after}\global\lTwoWHeadingPendingfalse\fi}
\AddToHook{begindocument/end}[latex2word-heading-layout]{%
\immediate\openout\lTwoWHeadingFile=resolved-headings.raw
\lTwoWHeadingSupportedtrue
\ifx\lTwoWSourceStartSection\lTwoWKernelStart\else\lTwoWHeadingSupportedfalse\fi
\ifx\@sect\lTwoWKernelSect
\ifx\@ssect\lTwoWKernelSSect\else\lTwoWHeadingSupportedfalse\fi
\else
\ifx\@sect\lTwoWHyperSect\ifx\@ssect\lTwoWHyperSSect
\ifx\H@old@sect\lTwoWKernelSect\ifx\H@old@ssect\lTwoWKernelSSect\lTwoWHeadingHypertrue\else\lTwoWHeadingSupportedfalse\fi
\else\ifx\H@old@sect\lTwoWNameSect\ifx\H@old@ssect\lTwoWNameSSect\ifx\NR@sect\lTwoWKernelSect\ifx\NR@ssect\lTwoWKernelSSect\lTwoWHeadingHypertrue\lTwoWHeadingNameReftrue\else\lTwoWHeadingSupportedfalse\fi\else\lTwoWHeadingSupportedfalse\fi\else\lTwoWHeadingSupportedfalse\fi\else\lTwoWHeadingSupportedfalse\fi\fi
\else\lTwoWHeadingSupportedfalse\fi\else\lTwoWHeadingSupportedfalse\fi
\fi
\ifx\@xsect\lTwoWKernelXSect\else\lTwoWHeadingSupportedfalse\fi
\iflTwoWHeadingSupported
\immediate\write\lTwoWHeadingFile{mechanism=native-displayed-startsection-v1}
\let\lTwoWHeadingSourceSect\@sect
\iflTwoWHeadingHyper
\iflTwoWHeadingNameRef
\def\NR@sect#1#2#3#4#5#6[#7]#8{\lTwoWKernelSect{#1}{#2}{#3}{#4}{#5}{\lTwoWHeadingAfter#6}[#7]{#8}}
\else
\def\H@old@sect#1#2#3#4#5#6[#7]#8{\lTwoWKernelSect{#1}{#2}{#3}{#4}{#5}{\lTwoWHeadingAfter#6}[#7]{#8}}
\fi
\def\@sect#1#2#3#4#5#6[#7]#8{\lTwoWHeadingBefore{0}\lTwoWHeadingSourceSect{#1}{#2}{#3}{#4}{#5}{#6}[#7]{#8}}
\else
\def\@sect#1#2#3#4#5#6[#7]#8{\lTwoWHeadingBefore{0}\lTwoWHeadingSourceSect{#1}{#2}{#3}{#4}{#5}{\lTwoWHeadingAfter#6}[#7]{#8}}
\fi
\let\lTwoWHeadingSourceSSect\@ssect
\iflTwoWHeadingHyper
\iflTwoWHeadingNameRef
\def\NR@ssect#1#2#3#4#5{\lTwoWKernelSSect{#1}{#2}{#3}{\lTwoWHeadingAfter#4}{#5}}
\else
\def\H@old@ssect#1#2#3#4#5{\lTwoWKernelSSect{#1}{#2}{#3}{\lTwoWHeadingAfter#4}{#5}}
\fi
\def\@ssect#1#2#3#4#5{\lTwoWHeadingBefore{1}\lTwoWHeadingSourceSSect{#1}{#2}{#3}{#4}{#5}}
\else
\def\@ssect#1#2#3#4#5{\lTwoWHeadingBefore{1}\lTwoWHeadingSourceSSect{#1}{#2}{#3}{\lTwoWHeadingAfter#4}{#5}}
\fi
\let\lTwoWHeadingSourceStart\@startsection
\let\lTwoWHeadingObservedSect\@sect
\let\lTwoWHeadingObservedSSect\@ssect
\let\lTwoWHeadingObservedHyperSect\H@old@sect
\let\lTwoWHeadingObservedHyperSSect\H@old@ssect
\let\lTwoWHeadingObservedNameSect\NR@sect
\let\lTwoWHeadingObservedNameSSect\NR@ssect
\def\lTwoWHeadingCheckNative{\ifx\@startsection\lTwoWObservedStartSection\else\immediate\write\lTwoWHeadingFile{lost=mechanism}\fi\ifx\@sect\lTwoWHeadingObservedSect\else\immediate\write\lTwoWHeadingFile{lost=mechanism}\fi\ifx\@ssect\lTwoWHeadingObservedSSect\else\immediate\write\lTwoWHeadingFile{lost=mechanism}\fi\ifx\@xsect\lTwoWKernelXSect\else\immediate\write\lTwoWHeadingFile{lost=mechanism}\fi\ifx\H@old@sect\lTwoWHeadingObservedHyperSect\else\immediate\write\lTwoWHeadingFile{lost=mechanism}\fi\ifx\H@old@ssect\lTwoWHeadingObservedHyperSSect\else\immediate\write\lTwoWHeadingFile{lost=mechanism}\fi\ifx\NR@sect\lTwoWHeadingObservedNameSect\else\immediate\write\lTwoWHeadingFile{lost=mechanism}\fi\ifx\NR@ssect\lTwoWHeadingObservedNameSSect\else\immediate\write\lTwoWHeadingFile{lost=mechanism}\fi}
\def\@startsection#1#2#3#4#5#6{\lTwoWHeadingCheckNative\iflTwoWHeadingPending\immediate\write\lTwoWHeadingFile{owner=\lTwoWHeadingOwner}\immediate\write\lTwoWHeadingFile{role=#1}\immediate\write\lTwoWHeadingFile{nobreak=\if@nobreak1\else0\fi}\fi\lTwoWHeadingSourceStart{#1}{#2}{#3}{#4}{#5}{#6}}
\let\lTwoWObservedStartSection\@startsection
\else\immediate\write\lTwoWHeadingFile{mechanism=unsupported}\fi
}
\AddToHook{enddocument/afterlastpage}[latex2word-heading-layout]{\iflTwoWHeadingSupported\lTwoWHeadingCheckNative\fi\immediate\closeout\lTwoWHeadingFile}
\makeatother
"""


def parse_executions(path, owners):
    records, mechanism = [], None
    for line in Path(path).read_text(encoding="ascii").splitlines():
        key, _, value = line.partition("=")
        if key == "mechanism":
            mechanism = value
        elif key == "lost":
            raise ValueError("sectioning mechanism changed after observer installation")
        elif key == "owner":
            records.append({"owner_id": value, "instance": 1})
        elif records:
            records[-1][key] = value if key == "role" else int(value)
    if mechanism != "native-displayed-startsection-v1":
        raise ValueError("unsupported sectioning mechanism")
    expected = {owner["owner_id"]: owner for owner in owners}
    counts = {}
    for record in records:
        owner = expected.get(record["owner_id"])
        counts[record["owner_id"]] = counts.get(record["owner_id"], 0) + 1
        record["instance"] = counts[record["owner_id"]]
        required = {f"{prefix}_{field}" for prefix in ("before", "after")
                    for field in ("natural_sp", "stretch_sp", "stretch_order", "shrink_sp", "shrink_order")}
        if not owner or not required.issubset(record) or record["role"] != owner["role"] or bool(record["starred"]) != owner["starred"]:
            raise ValueError("incomplete or mismatched source heading execution")
        if record["after_natural_sp"] <= 0:
            raise ValueError("run-in heading spacing cannot be represented as vertical paragraph glue")
    if set(counts) != set(expected) or any(value != 1 for value in counts.values()):
        raise ValueError("direct source owner requires exactly one matching execution")
    return records
