# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""models/build.sh with stub programs: no Blender, no dayzmake, no Wine."""
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

BUILD = Path(__file__).resolve().parent / "build.sh"
# the programs of the system that build.sh may use; nothing else is on its PATH
SYSTEM = ("bash", "cat", "cp", "dirname", "env", "find", "grep", "head", "mkdir", "mktemp", "mv", "rm", "sed", "sha256sum",
          "sort", "tr", "xargs")

DAYZMAKE = r'''#!PYTHON
"""Stands in for dayzmake. FAIL names the command that fails, OLD leaves out `model import`, VERSION is what it says."""
import json, os, pathlib, sys
args = [a for a in sys.argv[1:] if a not in ("-f", "-v")]
command = " ".join(args[:2]) if args[0] == "model" else args[0]
if command == "--version":
    print(os.environ.get("VERSION", "v9.9.9"))
elif command == "--help":
    for name in ("model import", "model edit", "model check", "img2paa", "unpack"):
        if not (name == "model import" and "OLD" in os.environ):
            print("    dayzmake", name, "[-v] ...")
    print("    dayzmake build [-v] [-f] [--proton-binarize] ...")
elif command == os.environ.get("FAIL"):
    sys.exit(f"error: {command} fails on purpose")
elif command == "model import":
    source, target = map(pathlib.Path, args[2:])
    target.write_text("imported " + source.read_text())
elif command == "model edit":
    assert args[2:5] == ["--from-blender", "--mass", "10000"], args
    source, target = map(pathlib.Path, args[5:])
    target.write_text("MLOD " + source.read_text())
elif command == "model check":
    assert all(pathlib.Path(a).read_text().startswith("MLOD") for a in args[2:])
elif command == "img2paa":
    kind, source, target = args[args.index("-t") + 1], args[-2], args[-1]
    pathlib.Path(target).write_bytes({"dxt1": b"\x01\xff", "dxt5": b"\x05\xff"}[kind] + b"mipmap")
elif command == "build":
    assert "--proton-binarize" in args, args
    addon, pbo = map(pathlib.Path, args[-2:])
    assert (addon / "$PBOPREFIX$").read_text().strip() == "naves\\plants"
    assert (addon / "config.cpp").is_file()
    if "MISSING" in os.environ:
        print('In file bush/a.p3d: warning: Model references texture "naves\\plants\\bush\\gone_ca.paa", which is not '
              'in the addon. [missing-texture]', file=sys.stderr)
    entries = {str(f.relative_to(addon)): f.read_bytes().hex() for f in sorted(addon.rglob("*")) if f.is_file()}
    pbo.write_text(json.dumps(entries))
elif command == "unpack":
    pbo, folder = map(pathlib.Path, args[-2:])
    entries = json.loads(pbo.read_text())
    for name, data in entries.items():
        if name.endswith(".p3d"):
            (folder / name).parent.mkdir(parents=True, exist_ok=True)
            if "SURFACES_LOST" not in os.environ:  # binarize.exe puts the materials into the model
                text = bytes.fromhex(data).decode()
                data += "".join(content for path, content in entries.items() if path.endswith(".rvmat")
                                and "naves/plants/" + path in text.replace("\\", "/"))
            (folder / name).write_bytes(
                b"MLOD " if name == os.environ.get("NOT_BINARIZED") else b"ODOL " + bytes.fromhex(data))
else:
    sys.exit(f"the stub does not know {args}")
'''

BLENDER = r'''#!PYTHON
import pathlib, sys
from PIL import Image
assert sys.argv[-3:-1] == ["--", "--out"] and "--python-exit-code" in sys.argv, sys.argv
out = pathlib.Path(sys.argv[-1])
Image.new("RGBA", (4, 4), (1, 2, 3, 200)).save(out / "rendered_ca.png")
(out / "sheet.json").write_text("{}")
'''

BUSH = r'''
import argparse, pathlib
import plantkit.mlod
parser = argparse.ArgumentParser()
parser.add_argument("--pictures", type=pathlib.Path, required=True)
parser.add_argument("--out", type=pathlib.Path, required=True)
args = parser.parse_args()
assert list(args.pictures.glob("*_ca.png"))
for name in ("a", "b"):
    (args.out / f"{name}.json").write_text(f"model {name}")
'''


def files(folder):
    return {str(f.relative_to(folder)): f.read_bytes() for f in sorted(folder.rglob("*")) if f.is_file()}


class Build(unittest.TestCase):
    def setUp(self):
        self.temp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.scratch, self.bin, self.plant = (self.temp / n for n in ("scratch", "bin", "plants/bush"))
        for folder in (self.scratch, self.bin, self.plant, self.temp / "home"):
            folder.mkdir(parents=True)
        for name in SYSTEM:
            (self.bin / name).symlink_to(shutil.which(name))
        self.program("python3", f'#!/bin/sh\nexec "{sys.executable}" "$@"\n')
        self.program("dayzmake", DAYZMAKE)
        self.program("proton/proton", "")
        self.program("tools/Bin/Binarize/binarize.exe", "")
        (self.plant / "bush.py").write_text(BUSH)
        for name in ("leaves", "trunk"):
            (self.plant / f"{name}.rvmat").write_text(f"// {name}\n")
        self.picture("sheet_ca")
        self.picture("bark_co")
        for name in ("source", "built"):
            (self.plant / name).mkdir()
            (self.plant / name / "old.p3d").write_text(f"old {name}")

    def program(self, name, text):
        path = self.bin / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text.replace("#!PYTHON", f"#!{sys.executable}"))
        path.chmod(0o755)

    def broken(self, name, when, how):
        """Replaces a program of the system: `how` runs if its arguments match the shell pattern `when`."""
        (self.bin / name).unlink()
        self.program(name, f'#!/bin/sh\ncase "$*" in {when}) {how};; esac\nexec {shutil.which(name)} "$@"\n')

    def picture(self, name):
        from PIL import Image
        Image.new("RGBA", (4, 4), (10, 20, 30, 255)).save(self.plant / f"{name}.png")

    def build(self, *options, plant=None, **env):
        env = {"PATH": str(self.bin), "HOME": str(self.temp / "home"), "NAVES_MODELS_TMP": str(self.scratch),
               "DAYZ_TOOLS": str(self.bin / "tools"), "PROTON": str(self.bin / "proton"), **env}
        return subprocess.run([str(BUILD), str(plant or self.plant), *options], env=env, capture_output=True, text=True,
                              check=False)

    def models_name(self, *paths):
        """The models name these files, each between two zero bytes as in a .p3d."""
        text = "".join(f"\0{path}\0" for path in paths)
        (self.plant / "bush.py").write_text(BUSH.replace('f"model {name}"', repr(text)))

    def assert_fails(self, *names, **env):
        """The build fails, names each of `names`, and leaves no trace."""
        before = files(self.plant)
        done = self.build(**env)
        self.assertNotEqual(done.returncode, 0, done.stdout)
        for name in names:
            self.assertIn(name, done.stderr)
        self.assertEqual(files(self.plant), before)
        self.assertEqual(sorted(p.name for p in self.plant.iterdir() if p.is_dir()), ["built", "source"])
        self.assertEqual(list(self.scratch.iterdir()), [])

    def assert_builds(self, *options, **env):
        done = self.build(*options, **env)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done

    def test_a_missing_program_is_named(self):
        for name in ("dayzmake", "python3"):
            with self.subTest(name):
                (self.bin / name).rename(self.temp / name)
                self.assert_fails(name)
                (self.temp / name).rename(self.bin / name)

    def test_blender_is_needed_only_for_a_plant_with_textures(self):
        (self.plant / "textures.py").write_text("")
        self.assert_fails("blender")

    def test_a_dayzmake_without_import_is_named_with_its_version(self):
        self.assert_fails("dayzmake", "v9.9.9", "model import", OLD="1")

    def test_a_dayzmake_before_3_4_1_is_too_old(self):
        for version in ("v3.3.9", "v2.10.5", "3.4.0", "v3.4.0-7-gabcdef0", "v3.4.1-rc1", "3.4.1-beta.2"):
            with self.subTest(version):
                self.assert_fails(f"dayzmake {version}", "3.4.1", VERSION=version)
        self.assert_fails("nonsense", VERSION="nonsense")
        for version in ("v3.4.1", "3.4.2", "v3.4.10", "v3.10.0", "v4.0.0", "v3.4.1-7-gabcdef0", "v3.4.2-rc1", "v3.4.08"):
            with self.subTest(version):
                self.assert_builds(VERSION=version)

    def test_missing_dayz_tools_and_proton_are_named(self):
        self.assert_fails("binarize.exe", "DAYZ_TOOLS", DAYZ_TOOLS=str(self.temp))
        self.assert_fails("Proton", "PROTON", PROTON=str(self.temp))

    def test_a_failing_step_is_named_and_changes_nothing(self):
        for step in ("model import", "model edit", "model check", "img2paa", "unpack"):
            with self.subTest(step):
                self.assert_fails(step, FAIL=step)
        self.assert_fails("binarize", FAIL="build")

    def test_a_failing_bush_script_changes_nothing(self):
        for text in ("raise SystemExit('no bush')", "", "import sys; sys.exit(3)"):
            with self.subTest(text):
                (self.plant / "bush.py").write_text(text)
                self.assert_fails("bush.py")

    def test_a_texture_that_the_addon_lacks_is_an_error(self):
        self.assert_fails("gone_ca.paa", MISSING="1")

    def test_when_the_second_folder_cannot_be_replaced_the_first_one_comes_back(self):
        self.broken("mv", "*/new/built*", "echo 'mv fails' >&2; exit 1")
        self.assert_fails("mv fails")

    def test_a_folder_that_cannot_be_put_back_is_named_and_the_other_one_is_put_back(self):
        self.broken("mv", "*/new/built*|*/old/source\\ *", "exit 1")
        done = self.build()
        self.assertNotEqual(done.returncode, 0)
        left, = self.plant.glob(".new-models.*")
        self.assertIn(str(left / "old/source"), done.stderr)
        self.assertNotIn(str(left / "old/built"), done.stderr)
        self.assertEqual((left / "old/source/old.p3d").read_text(), "old source")
        self.assertEqual(files(self.plant / "built"), {"old.p3d": b"old built"})

    def test_what_a_killed_build_left_stops_the_next_one(self):
        old = self.plant / ".new-models.abc123/old/source"
        old.mkdir(parents=True)
        (self.bin / "dayzmake").unlink()  # it stops before it looks at the tools
        before = files(self.plant)
        done = self.build()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn(str(old.parent.parent), done.stderr)
        self.assertIn("old/", done.stderr)
        self.assertEqual(files(self.plant), before)

    def test_a_picture_that_cannot_be_copied_is_an_error(self):
        self.broken("cp", "*bark_co.png*", "echo 'cp fails' >&2; exit 1")
        self.assert_fails("cp fails", "pictures")

    def test_a_list_of_files_that_is_cut_off_is_an_error(self):
        for ending in (".json", ".png", ".rvmat"):
            with self.subTest(ending):
                self.program("cut", f'#!/bin/sh\n[ "$1" != -z ] || exec {shutil.which("sort")} "$@"\n'
                                    f'read -r first\ncase "$first" in *{ending}) echo "$first"; exit 2;; esac\n'
                                    f'{{ echo "$first"; cat; }} | {shutil.which("sort")} "$@"\n')
                (self.bin / "sort").unlink()
                (self.bin / "cut").rename(self.bin / "sort")
                self.assert_fails(f"{ending} files")

    def test_a_search_for_proton_that_fails_says_so(self):
        (self.temp / "steam/steamapps/common").mkdir(parents=True)
        self.broken("find", "*Proton*", "exit 1")
        self.assert_fails("Proton", STEAM_ROOT=str(self.temp / "steam"), PROTON="")

    def test_a_build_log_that_cannot_be_searched_is_an_error(self):
        self.broken("grep", "*missing-*", "exit 2")
        self.assert_fails("build.log")

    def test_a_material_that_names_a_missing_file_is_an_error(self):
        material = self.plant / "leaves.rvmat"
        material.write_text('texture = "naves\\plants\\bush\\gone_no.paa"; other = "naves\\plants\\bush\\sheet_ca.paa";\n')
        self.assert_fails("leaves.rvmat", "gone_no.paa")

    def test_a_material_may_name_shipped_files_in_any_case_and_files_of_the_game(self):
        (self.plant / "leaves.rvmat").write_text(
            '// not "naves\\plants\\bush\\gone_no.paa"\ntexture = "Naves\\Plants\\BUSH\\Sheet_CA.paa";\n'
            'texture = "\\naves\\plants\\bush\\bark_co.paa";\ntexture = "dz\\plants\\tree\\data\\x.paa";\n')
        self.assert_builds()

    def test_a_model_that_is_not_binarized_is_an_error(self):
        self.assert_fails("b.p3d", "ODOL", NOT_BINARIZED="bush/b.p3d")

    def test_a_surface_that_binarize_leaves_out_is_an_error(self):
        surface = "dz\\data\\data\\penetration\\wood.bisurf"
        (self.plant / "trunk.rvmat").write_text(f'surfaceInfo = "{surface}";\n')
        self.assert_builds(SURFACES_LOST="1")  # no model uses it
        self.models_name("naves\\plants\\bush\\trunk.rvmat")
        self.assert_builds()
        self.assert_fails("a.p3d", surface, "trunk.rvmat", SURFACES_LOST="1")

    def test_a_model_that_names_a_material_of_the_game_is_an_error(self):
        ours = "Naves\\Plants\\bush\\trunk.rvmat"
        self.models_name(ours, "\\" + ours, "dz\\plants\\tree\\data\\x.paa")
        self.assert_builds()
        wood, foliage = (f"dz\\data\\data\\penetration\\{n}" for n in ("wood.rvmat", "coniferFoliage.RVMAT"))
        self.models_name(ours, wood, foliage, wood)
        self.assert_fails("a.p3d", wood, foliage)
        self.models_name("other\\naves\\plants\\bush\\trunk.rvmat")
        self.assert_fails("a.p3d", "other\\naves")

    def test_a_good_build_replaces_both_folders(self):
        self.assert_builds()
        self.assertEqual(sorted(files(self.plant / "source")), ["a.p3d", "b.p3d"])
        built = files(self.plant / "built")
        self.assertEqual(sorted(built), ["SOURCES.sha256", "a.p3d", "b.p3d", "bark_co.paa", "leaves.rvmat",
                                         "sheet_ca.paa", "trunk.rvmat"])
        self.assertEqual(built["a.p3d"], b"ODOL MLOD imported model a")
        self.assertEqual((self.plant / "source/a.p3d").read_bytes(), b"MLOD imported model a")
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assertEqual(sorted(p.name for p in self.plant.iterdir() if p.is_dir()), ["built", "source"])

    def test_the_textures_have_the_format_of_their_kind(self):
        self.assert_builds()
        built = files(self.plant / "built")
        self.assertEqual(built["sheet_ca.paa"][:2], b"\x05\xff")
        self.assertEqual(built["bark_co.paa"][:2], b"\x01\xff")

    def test_the_checksums_are_of_the_scripts_sources_and_materials(self):
        (self.plant / "test_bush.py").write_text("")
        self.assert_builds()
        lines = (self.plant / "built/SOURCES.sha256").read_text().splitlines()
        self.assertEqual([line.split("  ")[1] for line in lines],
                         ["bush.py", "leaves.rvmat", "source/a.p3d", "source/b.p3d", "trunk.rvmat"])
        subprocess.run(["sha256sum", "--strict", "-c", "built/SOURCES.sha256"], cwd=self.plant, check=True,
                       capture_output=True)

    def test_a_plant_beside_plantkit_has_its_checksums_too(self):
        models = self.temp / "models"
        shutil.copytree(BUILD.parent / "plantkit", models / "plantkit", ignore=shutil.ignore_patterns("__pycache__"))
        for name in ("build.sh", "config.cpp"):
            shutil.copy(BUILD.parent / name, models)
        shutil.copytree(self.plant, models / "bush")
        with mock.patch(f"{__name__}.BUILD", models / "build.sh"):
            done = self.build(plant=models / "bush")
        self.assertEqual(done.returncode, 0, done.stderr)
        names = [line.split("  ")[1] for line in (models / "bush/built/SOURCES.sha256").read_text().splitlines()]
        self.assertEqual(names[:3], ["../plantkit/__init__.py", "../plantkit/grow.py", "../plantkit/mlod.py"])
        self.assertEqual(names[3], "bush.py")

    def test_a_second_build_gives_the_same_bytes(self):
        self.assert_builds()
        first = files(self.plant)
        self.assert_builds()
        self.assertEqual(files(self.plant), first)

    def test_a_plant_without_results_gets_them(self):
        for name in ("source", "built"):
            shutil.rmtree(self.plant / name)
        self.assert_builds()
        self.assertTrue((self.plant / "built/a.p3d").is_file())

    def test_the_pictures_come_from_blender_if_the_plant_has_textures(self):
        self.program("blender", BLENDER)
        (self.plant / "textures.py").write_text("")
        self.assert_builds()
        built = files(self.plant / "built")
        self.assertIn("rendered_ca.paa", built)
        self.assertNotIn("sheet_ca.paa", built)

    def test_keep_leaves_the_scratch_folder_and_prints_it(self):
        done = self.assert_builds("--keep")
        kept, = self.scratch.iterdir()
        self.assertIn(str(kept), done.stdout + done.stderr)

    def test_a_plant_that_does_not_exist_is_an_error(self):
        done = self.build(plant="no_such_plant")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("no_such_plant", done.stderr)


class Shipped(unittest.TestCase):
    def test_what_is_built_is_made_from_the_scripts_as_they_are(self):
        """A failure here means: run models/build.sh again and commit source/ and built/."""
        plants = [bush.parent for bush in BUILD.parent.glob("*/bush.py")]
        self.assertTrue(plants)
        for plant in plants:
            lines = (plant / "built/SOURCES.sha256").read_text().splitlines()
            listed = dict(line.split("  ")[::-1] for line in lines)
            inputs = [p for folder in (plant, BUILD.parent / "plantkit") for p in folder.glob("*.py")
                      if not p.name.startswith("test_")]
            inputs += [*plant.glob("*.rvmat"), *plant.glob("source/*")]
            names = {os.path.relpath(p, plant): hashlib.sha256(p.read_bytes()).hexdigest() for p in inputs}
            self.assertEqual(listed, names, plant.name)


if __name__ == "__main__":
    unittest.main()
