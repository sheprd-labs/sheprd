"""Small live tasks. Grade final text and a closed set of files, never run submissions."""
import ast
from dataclasses import dataclass
from itertools import product
import operator
import os
from pathlib import Path
import stat


@dataclass(frozen=True)
class _Task:
    prompts: tuple[str, ...]
    answers: tuple[str, ...]
    initial: dict[str, str]
    expected: dict[str, str]


_PREFIX = '''def overlaps(a, b, c, d):
    """Whether integer spans [a,b) and [c,d) share a point."""
    return '''
_BUG = _PREFIX + "a <= d and c <= b\n"


def _modules(name: str) -> dict[str, str]:
    # Only interpolate references to the exported symbol. Other scopes,
    # a wire field and the legacy example deliberately share its old spelling.
    return {
        "labels.py": f'''def {name}(value):
    return value.strip().lower()
''',
        "ingest.py": f'''from labels import {name}


def ingest(row):
    return {name}(row["normalize"])
''',
        "render.py": f'''import labels


def render(row):
    return labels.{name}(row["title"])


def preview(normalize, row):
    return normalize(row["title"])
''',
        "legacy.py": '''# Legacy normalize API
def normalize(value):
    return value.upper()
''',
    }


_TASKS = {
    "exact": _Task(
        ("Reply with exactly KESTREL-731 in plain text. Use no tools.",),
        ("KESTREL-731",), {}, {},
    ),
    "trace": _Task(
        ("""Without tools, trace this Python code. Reply with only the printed line.
items = [2, 5, 2, 7]
seen = {}
for i, x in enumerate(items):
    seen.setdefault(x, []).append(i)
copy = seen.copy()
copy[2].pop(0)
copy[5] = [9]
print(sum(seen[2]), seen[5][0], len(copy))""",),
        ("2 1 3",), {}, {},
    ),
    "correction": _Task(
        (
            "Remember these records in input order: oak=4, ash=2, yew=4, elm=6. "
            "When asked to report, sort by ascending value, preserving ties, and "
            "return only names separated by commas without spaces. Use no tools. "
            "For this turn reply only READY.",
            "Correction: ash is 4. Sort by descending value instead. Keep all other "
            "rules and data. Report now.",
        ),
        ("READY", "elm,oak,ash,yew"), {}, {},
    ),
    "fix": _Task(
        ("In spans.py change only the expression after 'return ' to correctly test "
         "overlap for all integer endpoints. Touching, empty and reversed spans do "
         "not overlap. Use a single ASCII expression of at most 240 characters. "
         "Use only comparisons of endpoints (optionally combined with min/max), "
         "parentheses and boolean and/or/not on comparisons. No comments or other "
         "changes. Reply only DONE.",),
        ("DONE",), {"spans.py": _BUG}, {},
    ),
    "refactor": _Task(
        ("Rename the function labels.normalize to canonical_label in its definition "
         "and every import and use of that function. Preserve unrelated identifiers, "
         "strings, comments, whitespace and all other bytes. Do not add files. "
         "Reply only DONE.",),
        ("DONE",), _modules("normalize"), _modules("canonical_label"),
    ),
}
NAMES = tuple(_TASKS)


def prepare(task: str, workspace: Path) -> list[str]:
    spec = _TASKS[task]
    workspace.mkdir(exist_ok=True)
    if workspace.is_symlink() or any(workspace.iterdir()):
        raise ValueError("task requires a fresh empty workspace")
    for name, contents in spec.initial.items():
        path = workspace / name
        path.write_bytes(contents.encode())
        path.chmod(0o600)
    return list(spec.prompts)


_COMPARE = {
    ast.Lt: operator.lt, ast.LtE: operator.le,
    ast.Gt: operator.gt, ast.GtE: operator.ge,
    ast.Eq: operator.eq, ast.NotEq: operator.ne,
}


def _endpoint(node, values):
    if isinstance(node, ast.Name):
        return values[node.id]
    if (isinstance(node, ast.Call) and isinstance(node.func, ast.Name)
            and len(node.args) >= 2 and not node.keywords):
        combine = {"min": min, "max": max}[node.func.id]
        return combine(_endpoint(arg, values) for arg in node.args)
    raise ValueError("invalid endpoint")


def _predicate(node, values):
    if isinstance(node, ast.Compare):
        left = _endpoint(node.left, values)
        result = True
        for op, arg in zip(node.ops, node.comparators):
            right = _endpoint(arg, values)
            result &= _COMPARE[type(op)](left, right)
            left = right
        return result
    if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.Not):
        return not _predicate(node.operand, values)
    if isinstance(node, ast.BoolOp):
        # Visit even short-circuited operands to reject out-of-grammar code.
        parts = [_predicate(part, values) for part in node.values]
        return all(parts) if isinstance(node.op, ast.And) else any(parts)
    raise ValueError("invalid predicate")


def _correct_fix(contents: str) -> bool:
    if not contents.startswith(_PREFIX) or not contents.endswith("\n"):
        return False
    expr = contents[len(_PREFIX):-1]
    if not expr.isascii() or not expr.isprintable() or len(expr) > 240 or "#" in expr:
        return False
    try:
        predicate = ast.parse(expr, mode="eval").body
        # Only relative ordering matters in this grammar. Four values cover
        # every possible ordering and tie, including empty and inverted spans.
        for a, b, c, d in product((-3, -1, 0, 7), repeat=4):
            expected = not set(range(a, b)).isdisjoint(range(c, d))
            if _predicate(predicate, dict(a=a, b=b, c=c, d=d)) != expected:
                return False
    except (KeyError, ValueError, SyntaxError):
        return False
    return True


def grade(task: str, workspace: Path, answers: list[str]) -> bool:
    spec = _TASKS[task]
    if tuple(answer.strip() for answer in answers) != spec.answers:
        return False
    try:
        if workspace.is_symlink():
            return False
        remaining = set(spec.initial)
        with os.scandir(workspace) as entries:
            for entry in entries:
                if entry.name not in remaining:
                    return False
                remaining.remove(entry.name)
        if remaining:
            return False
        for name in spec.initial:
            flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
            with os.fdopen(os.open(workspace / name, flags), "rb") as source:
                info = os.fstat(source.fileno())
                if info.st_mode != (stat.S_IFREG | 0o600) or info.st_nlink != 1:
                    return False
                data = source.read(4097)
            if task == "fix":
                if not _correct_fix(data.decode("ascii")):
                    return False
            elif data != spec.expected[name].encode():
                return False
        return True
    except (OSError, UnicodeError):
        return False
