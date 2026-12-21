"""An inventory in a doc: the lines from an `<!-- inventory -->` line to the next heading. It names files to
give each one a verdict, so it calls none of them and teaches no command; the lints that read a name in a
doc as a caller or a use (lint-dead-code.py, lint-old-names.py) read it blank. docs/architecture.md "Rust or
bash" is one, and tests/integ/tree_scans.bats checks that every file it names exists."""
import re

SECTION = re.compile(r'^<!-- inventory -->$(?:\n(?!#).*)*', re.M)


def blank_inventory(text):
    """text with each inventory turned to spaces, its newlines kept, so every offset and line stays where it was."""
    return SECTION.sub(lambda m: re.sub(r'[^\n]', ' ', m.group()), text)
