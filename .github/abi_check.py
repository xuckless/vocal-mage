#!/usr/bin/env python3
"""Fail when a new C header would break a program built against the old one: abi_check.py OLD NEW.

Allowed: new functions, constants and structs, and new fields at the end of a struct. Changing VM_ABI_VERSION
declares a break and skips the check.
"""

import re
import sys

# Read as arrays, so their size is part of the ABI: they may not grow at all.
ARRAY_ELEMENTS = {"vm_word", "vm_voice"}


def surface(path):
    with open(path, encoding="utf-8") as header:
        text = re.sub(r"/\*.*?\*/", " ", header.read(), flags=re.S)
    structs = {
        name: [" ".join(field.split()) for field in body.split(";") if field.strip()]
        for body, name in re.findall(r"typedef struct \w+ \{(.*?)\} (\w+);", text, flags=re.S)
    }
    constants = dict(re.findall(r"\b(VM_\w+)\s*=\s*(-?\d+)", text))
    constants["VM_ABI_VERSION"] = re.search(r"#define VM_ABI_VERSION (\w+)", text)[1]
    # Parameter names are not part of the ABI.
    functions = {
        " ".join(re.sub(r"\b\w+(?=\s*[,)])", "", declaration).split())
        for declaration in re.findall(r"^VM_API\s+([^;]+);", text, flags=re.M)
    }
    return structs, constants, functions


old_structs, old_constants, old_functions = surface(sys.argv[1])
new_structs, new_constants, new_functions = surface(sys.argv[2])

if old_constants["VM_ABI_VERSION"] != new_constants["VM_ABI_VERSION"]:
    print("VM_ABI_VERSION changed; nothing to compare")
    sys.exit(0)

broken = [
    f"struct {name} changed"
    for name, fields in old_structs.items()
    if new_structs.get(name, [])[: None if name in ARRAY_ELEMENTS else len(fields)] != fields
]
broken += [f"constant {name} changed or removed" for name, value in old_constants.items() if new_constants.get(name) != value]
broken += [f"function changed or removed: {declaration}" for declaration in sorted(old_functions - new_functions)]
sys.exit("\n".join(broken) or None)
