"""Read private build settings and render deployment templates outside Git."""
import argparse
import os
from pathlib import Path
import re

TOKEN = re.compile(r"\{\{(MUSTER_[A-Z0-9_]+_HOST)\}\}")


def host(key, *, required=True):
    value = os.environ.get(key, "")
    if not value and not required:
        return None
    if (len(value) > 253 or "." not in value
            or not re.fullmatch(r"[A-Za-z]+", value.rsplit(".", 1)[1])
            or not all(re.fullmatch(r"[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?", s)
                       for s in value.split("."))):
        raise ValueError(f"Set {key} to a DNS host name without scheme, port or path")
    return value


def render(text):
    return TOKEN.sub(lambda match: host(match[1]), text)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("template", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        result = render(args.template.read_text(encoding="utf-8"))
    except ValueError as error:
        parser.error(str(error))
    with args.output.open("x", encoding="utf-8") as out:
        out.write(result)
