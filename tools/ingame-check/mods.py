# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Finds the mods of a build's mods.json on this machine, for mods.sh.

    python3 -I mods.py <build dir> <steam root>

Prints, for every mod in load order, `link<TAB><name of its link><TAB><folder>` and one `key<TAB><file>` line for
each of its .bikey files; the notes of the file and every warning go to stderr. A build without mods.json has no
mods. Nothing is written. Fails with a message when the file cannot be used or a mod is not there.
"""
import json
import os
import re
import sys
import tomllib

# the DayZ client
APP = "221100"


class Fail(Exception):
    pass


def child(folder, name):
    """The entry `name` of `folder` in any case, as Windows finds it; None when there is none."""
    exact = os.path.join(folder, name)
    if os.path.exists(exact):
        return exact
    try:
        entries = sorted(os.listdir(folder))
    except OSError:
        return None
    return next((os.path.join(folder, e) for e in entries if e.casefold() == name.casefold()), None)


def printable(text):
    return "".join(c for c in str(text) if c.isprintable())[:200]


def workshop_folders(steam_root):
    """The Workshop content folders of the Steam root and of the libraries it names."""
    libraries = [steam_root]
    try:
        with open(os.path.join(steam_root, "steamapps", "libraryfolders.vdf"), encoding="utf-8",
                  errors="replace") as f:
            found = re.findall(r'"path"\s+"((?:[^"\\]|\\.)*)"', f.read())
        libraries += [re.sub(r"\\(.)", r"\1", path) for path in found]
    except OSError:
        pass  # one library only
    return [os.path.join(library, "steamapps", "workshop", "content", APP) for library in libraries]


def mods_path():
    """The mods folder of Náves' settings (`[models] mods_path`), or None."""
    base = os.environ.get("XDG_CONFIG_HOME") or os.path.join(os.environ.get("HOME", ""), ".config")
    settings = os.path.join(base, "naves", "settings.toml")
    try:
        with open(settings, "rb") as f:
            models = tomllib.load(f).get("models")
    except FileNotFoundError:
        return None
    except (OSError, ValueError) as error:
        raise Fail(f"cannot read {settings}: {error}") from error
    path = models.get("mods_path") if isinstance(models, dict) else None
    return path if isinstance(path, str) and path else None


def locate(mod, index, steam_root):
    """The link name and the folder of one entry of mods.json."""
    if not isinstance(mod, dict):
        raise Fail("mods.json: a mod is not an object")
    name = printable(mod.get("name", "?"))
    number = mod.get("workshop_id")
    if number is not None:
        if type(number) is not int or number <= 0:
            raise Fail(f"mods.json: the Workshop id of {name} is not a number")
        for content in workshop_folders(steam_root):
            folder = os.path.join(content, str(number))
            if os.path.isdir(folder):
                return f"@naves_dep_{number}", folder
        raise Fail(f"the mod {name} (Workshop {number}) is not downloaded; get it at "
                   f"https://steamcommunity.com/sharedfiles/filedetails/?id={number}")
    wanted = mod.get("folder")
    if (not isinstance(wanted, str) or wanted in ("", ".", "..") or any(c in wanted for c in "/\\:")
            or not wanted.isprintable()):
        raise Fail(f"mods.json: the mod {name} has no usable folder name")
    base = mods_path()
    folder = child(base, wanted) if base else None
    if folder is None or not os.path.isdir(folder):
        where = f"in {base}" if base else "(Náves' settings name no mods folder)"
        raise Fail(f"the mod {name}: there is no folder {wanted} {where}")
    # a folder name may hold spaces or `;`, which -mod= cannot take
    return f"@naves_dep_f{index}", os.path.realpath(folder)


def keys_of(folder):
    """The .bikey files in the mod's keys folder (keys or key, in any case)."""
    found = []
    for entry in sorted(os.listdir(folder)):
        sub = os.path.join(folder, entry)
        if entry.casefold() in ("keys", "key") and os.path.isdir(sub):
            found += [os.path.join(sub, f) for f in sorted(os.listdir(sub))
                      if f.casefold().endswith(".bikey") and os.path.isfile(os.path.join(sub, f))]
    return found


def plain(path):
    if "\t" in path or "\n" in path:
        raise Fail(f"a path with a tab or a line break cannot be used: {path!r}")
    return path


def lines_of(build, steam_root):
    file = os.path.join(build, "mods.json")
    try:
        with open(file, encoding="utf-8") as f:
            data = json.load(f)
    except FileNotFoundError:
        return [], []
    except (OSError, ValueError, RecursionError) as error:
        raise Fail(f"cannot read {file}: {error}") from error
    mods = data.get("mods") if isinstance(data, dict) else None
    notes = data.get("notes", []) if isinstance(data, dict) else None
    if not isinstance(mods, list) or not isinstance(notes, list):
        raise Fail(f"{file} is not a mods.json of a build")
    lines, said = [], [f"note: {printable(n)}" for n in notes]
    for index, mod in enumerate(mods, 1):
        link, folder = locate(mod, index, steam_root)
        lines.append(f"link\t{link}\t{plain(folder)}")
        keys = keys_of(folder)
        if not keys:
            said.append(f"warning: {link} has no .bikey: a server with verifySignatures = 2 kicks the client")
        lines += [f"key\t{plain(key)}" for key in keys]
    return lines, said


def main(argv):
    try:
        lines, said = lines_of(argv[1], argv[2])
    except (Fail, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    for line in said:
        print(line, file=sys.stderr)
    for line in lines:
        print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
