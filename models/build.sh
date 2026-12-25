#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
#
# Builds the models of a plant: scripts to pictures and meshes, those to source/ (editable) and built/ (shipped).
#
#   models/build.sh <plant> [--keep]
#
# <plant> is the name of a folder below models/, or a path with a "/" to a plant folder anywhere. source/ and built/
# of the plant are replaced only when every step passed. --keep keeps the scratch folder and prints it.
# README.md beside this file says what a plant folder holds and what the build needs.
#
# Environment: STEAM_ROOT, DAYZ_TOOLS and PROTON as for dayzmake; NAVES_MODELS_TMP, where the scratch folder is made
# (default /var/tmp).
set -euf -o pipefail
export LC_ALL=C PYTHONDONTWRITEBYTECODE=1

die() { printf 'error: %s\n' "$*" >&2; exit 1; }

# run <name of the step> <command...>
run() {
    local step=$1
    shift
    printf '%s\n' "== $step"
    "$@" || die "$step failed"
}

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
plant_arg='' keep=''
for arg in "$@"; do
    case $arg in
        --keep) keep=1 ;;
        -*) die "unknown option $arg" ;;
        *) [[ -z $plant_arg ]] || die "only one plant at a time"; plant_arg=$arg ;;
    esac
done
[[ -n $plant_arg ]] || die "usage: $0 <plant> [--keep]"
[[ $plant_arg == */* ]] || plant_arg=$here/$plant_arg
[[ -f $plant_arg/bush.py ]] || die "no plant in $plant_arg: it has no bush.py"
plant=$(cd -- "$plant_arg" && pwd -P)
name=${plant##*/}
[[ $name =~ ^[a-z0-9_]+$ ]] || die "the plant folder $name needs a name of a-z, 0-9 and _: it is part of the path in the game"

# A build that was killed while it replaced the results leaves its folder: the only copy of the old ones may be in it.
left=$(find "$plant" -maxdepth 1 -name '.new-models.*') || die "cannot search $plant"
[[ -z $left ]] || die "a build of $name was killed while it replaced source/ and built/, and left:
$left
To restore: move what is in its old/ back to $plant, in place of what is there now. Then delete the folder."

# --- the tools, before any work -----------------------------------------------------------------------------------

need() { command -v "$1" >/dev/null || die "$1 is missing: $2"; }

need python3 "install Python 3"
for module in numpy PIL scipy; do
    python3 -c "import $module" 2>/dev/null || die "python3 has no module $module: install it (Debian: python3-${module,,})"
done
if [[ -f $plant/textures.py ]]; then
    need blender "textures.py of $name needs it"
fi
need dayzmake "https://github.com/bzed/dayzmake"
dayzmake_version=$(dayzmake --version) || die "dayzmake --version failed"
# older ones write textures without the colour tags (dayzmake#184) and do not check that collision parts are convex
[[ $dayzmake_version =~ ^v?([0-9]+)[.]([0-9]+)[.]([0-9]+)(.*)$ ]] || die "dayzmake has an unknown version: $dayzmake_version"
number=$((10#${BASH_REMATCH[1]} * 1000000 + 10#${BASH_REMATCH[2]} * 1000 + 10#${BASH_REMATCH[3]}))
# 3.4.1-rc1 comes before 3.4.1, but 3.4.1-7-gabcdef0 seven commits after it
[[ ${BASH_REMATCH[4]} != -* || ${BASH_REMATCH[4]} =~ ^-[0-9]+-g[0-9a-f]+ ]] || number=$((number - 1))
((number >= 3004001)) ||
    die "dayzmake $dayzmake_version is too old: 3.4.1 or newer is needed"
dayzmake_help=$(dayzmake --help) || die "dayzmake --help failed"
for command in 'model import' 'model edit' 'model check' img2paa build unpack; do
    [[ $dayzmake_help == *"dayzmake $command "* ]] ||
        die "dayzmake $dayzmake_version has no '$command': a newer dayzmake is needed"
done

# What `dayzmake build --proton-binarize` looks for, in the same places.
steam=''
for folder in "${STEAM_ROOT:-}" "$HOME/.steam/debian-installation" "$HOME/.steam/steam" "$HOME/.local/share/Steam"; do
    if [[ -n $folder && -d $folder/steamapps/common ]]; then
        steam=$folder/steamapps/common
        break
    fi
done
tools=${DAYZ_TOOLS:-$steam/DayZ Tools}
[[ -f $tools/Bin/Binarize/binarize.exe ]] ||
    die "binarize.exe is not in $tools: install DayZ Tools in Steam, or set STEAM_ROOT or DAYZ_TOOLS"
if [[ -n ${PROTON:-} ]]; then
    [[ -f $PROTON/proton ]] || die "no Proton in $PROTON (PROTON)"
else
    proton=''
    [[ -z $steam ]] || proton=$(find "$steam" -mindepth 2 -maxdepth 2 -path '*/Proton*/proton') ||
        die "cannot search $steam for Proton: set PROTON"
    [[ -n $proton ]] || die "no Proton found: install one in Steam, or set STEAM_ROOT or PROTON"
fi

# --- the scratch folder, and the way back -------------------------------------------------------------------------

work=$(mktemp -d "${NAVES_MODELS_TMP:-/var/tmp}/naves-models.XXXXXX")
swap='' swapping=''
cleanup() {
    local folder lost=''
    if [[ -n $swapping ]]; then
        # stopped between the two folders: put back what was there
        for folder in source built; do
            if [[ -e $swap/old/$folder ]]; then
                if ! { rm -rf -- "${plant:?}/$folder" && mv -- "$swap/old/$folder" "$plant/$folder"; }; then
                    printf 'error: %s/ was not restored: the old one is in %s\n' "$plant/$folder" "$swap/old/$folder" >&2
                    lost=1
                fi
            elif [[ ! -e $swap/new/$folder ]]; then
                # there was none before
                rm -rf -- "${plant:?}/$folder" || printf 'error: the new %s/ was not removed\n' "$plant/$folder" >&2
            fi
        done
    fi
    [[ -z $swap || -n $lost ]] || rm -rf -- "$swap" || printf 'error: %s was not removed\n' "$swap" >&2
    if [[ -n $keep ]]; then
        printf 'scratch folder: %s\n' "$work"
    else
        rm -rf -- "$work"
    fi
}
trap cleanup EXIT
# the Wine prefix of binarize.exe goes there too
export TMPDIR=$work

prefix='naves\plants'
addon=$work/addon         # what binarize.exe sees as P:\naves\plants
new=$work/new             # the new source/ and built/, and the materials for the checksums
mkdir -p "$work/pictures" "$work/json" "$work/import" "$work/unpacked" "$addon/$name" "$new/source" "$new/built"

# list <folder> <ending>: writes the file names without the ending, sorted, to $work/list. A file and no <(...),
# because mapfile does not see that a command in there failed.
list() {
    find "$1" -maxdepth 1 -type f -name "*$2" -printf '%f\n' | sort | sed "s/[.][a-z]*\$//" >"$work/list" ||
        die "cannot list the $2 files in $1"
}

# What the checksums are of. The scripts are in the list, so that a changed one without a new build is seen: as they are
# now, before they run. Those of plantkit have a path that is right from a plant folder beside it, so only such a one has them.
sums=$work/sums
mkdir -p "$sums/$name"
find "$plant" -maxdepth 1 -type f -name '*.py' ! -name 'test_*' -exec cp -t "$sums/$name" -- {} + ||
    die "cannot copy the scripts of $name"
if [[ ${plant%/*} == "$here" ]]; then
    mkdir "$sums/plantkit"
    find "$here/plantkit" -maxdepth 1 -type f -name '*.py' ! -name 'test_*' -exec cp -t "$sums/plantkit" -- {} + ||
        die "cannot copy plantkit"
fi

# --- pictures and meshes ------------------------------------------------------------------------------------------

if [[ -f $plant/textures.py ]]; then
    run "textures.py in blender" blender --background --factory-startup --python-exit-code 1 \
        --python "$plant/textures.py" -- --out "$work/pictures"
else
    # with "+" and not ";" find fails when cp does
    run "copy of the pictures" find "$plant" -maxdepth 1 -type f \( -name '*.png' -o -name sheet.json \) \
        -exec cp -t "$work/pictures" -- {} +
fi
run "bush.py" env PYTHONPATH="$here" python3 "$plant/bush.py" --pictures "$work/pictures" --out "$work/json"

list "$work/json" .json
mapfile -t models <"$work/list"
list "$work/pictures" .png
mapfile -t pictures <"$work/list"
list "$plant" .rvmat
mapfile -t materials <"$work/list"
[[ ${#models[@]} -gt 0 ]] || die "bush.py wrote no model"
[[ ${#pictures[@]} -gt 0 ]] || die "$name has no pictures"
for file in "${models[@]}" "${pictures[@]}" "${materials[@]}"; do
    [[ $file =~ ^[a-z0-9_]+$ ]] || die "the file $file needs a name of a-z, 0-9 and _"
done

# --- editable models ----------------------------------------------------------------------------------------------

for model in "${models[@]}"; do
    run "dayzmake model import ($model)" dayzmake model import "$work/json/$model.json" "$work/import/$model.p3d"
    run "dayzmake model edit ($model)" dayzmake model edit --from-blender --mass 10000 \
        "$work/import/$model.p3d" "$new/source/$model.p3d"
    run "dayzmake model check ($model)" dayzmake model check "$new/source/$model.p3d"
    # binarize.exe drops the surface of a material that it does not find, without a message (dayzmake#185)
    status=0
    LC_ALL=C grep -aoiE '[[:print:]]*[.]rvmat' -- "$new/source/$model.p3d" >"$work/list" || status=$?
    [[ $status -le 1 ]] || die "cannot search $model.p3d"
    foreign=$(sed '/^\\\{0,1\}naves\\plants\\/Id' "$work/list" | sort -u) || die "cannot search $model.p3d"
    [[ -z $foreign ]] || die "$model.p3d names materials outside $prefix, write materials of our own: ${foreign//$'\n'/, }"
    cp -- "$new/source/$model.p3d" "$addon/$name/"
done

# --- the addon: textures first, because binarize.exe reads their alpha --------------------------------------------

for picture in "${pictures[@]}"; do
    case $picture in
        *_ca | *_mca) type=dxt5 ;;
        *) type=dxt1 ;;
    esac
    run "dayzmake img2paa ($picture)" dayzmake img2paa -t "$type" "$work/pictures/$picture.png" \
        "$addon/$name/$picture.paa"
done
for material in "${materials[@]}"; do
    cp -- "$plant/$material.rvmat" "$addon/$name/"
    cp -- "$plant/$material.rvmat" "$new/"
done
for material in "${materials[@]}"; do
    # what it names below our prefix, without comments, in lower case and with "/": all our files have such names
    # each quote becomes a line break, so that every text stands on a line of its own
    sed 's|//.*||' "$new/$material.rvmat" | tr '\\"A-Z' '/\na-z' | sed -n 's|^/*naves/plants/||p' >"$work/list" ||
        die "cannot read $material.rvmat"
    while IFS= read -r file; do
        [[ -f $addon/$file ]] || die "$material.rvmat names $prefix\\${file//\//\\}, which the plant does not have"
    done <"$work/list"
done
cp -- "$here/config.cpp" "$addon/"
# shellcheck disable=SC2016 # the name of the file has the dollar signs
printf '%s\n' "$prefix" >"$addon/"'$PBOPREFIX$'

printf '%s\n' "== binarize.exe (dayzmake build --proton-binarize)"
if ! dayzmake build -v --proton-binarize "$addon" "$work/plants.pbo" 2>"$work/build.log"; then
    cat "$work/build.log" >&2
    die "binarize.exe (dayzmake build --proton-binarize) failed"
fi
cat "$work/build.log" >&2
# dayzmake only warns, and the model would lose its material or the alpha of its texture
status=0
grep -iE '"\\?naves\\plants\\.*\[missing-(texture|material)\]' "$work/build.log" >&2 || status=$?
case $status in
    0) die "the models name files that the plant does not have" ;;
    1) ;; # none
    *) die "cannot search $work/build.log" ;;
esac
run "dayzmake unpack" dayzmake unpack --only "$name\\*.p3d" "$work/plants.pbo" "$work/unpacked"

# holds <file> <text>: whether the text is in the file, in any case
holds() {
    local found=0
    grep -aqiF -e "$2" -- "$1" || found=$?
    [[ $found -le 1 ]] || die "cannot search $1"
    return "$found"
}

for model in "${models[@]}"; do
    file=$work/unpacked/$name/$model.p3d
    magic=$(head -c 4 -- "$file" | tr -d '\0') || die "the addon has no $model.p3d"
    [[ $magic == ODOL ]] || die "$model.p3d is not binarized: it does not start with ODOL"
    # the game reads the surface of a material (bullets, sound) from the model
    # the search covers the whole file: a surface that two used materials share passes if one of them kept it
    for material in "${materials[@]}"; do
        holds "$file" "$prefix\\$name\\$material.rvmat" || continue
        sed 's|//.*||' "$new/$material.rvmat" | tr '"' '\n' | sed -n '/surfaceInfo/I{n;p}' >"$work/list" ||
            die "cannot read $material.rvmat"
        while IFS= read -r surface; do
            holds "$file" "$surface" || die "$model.p3d has not got the surface $surface of $material.rvmat"
        done <"$work/list"
    done
    cp -- "$file" "$new/built/"
done
for picture in "${pictures[@]}"; do cp -- "$addon/$name/$picture.paa" "$new/built/"; done
for material in "${materials[@]}"; do cp -- "$new/$material.rvmat" "$new/built/"; done
for material in "${materials[@]}"; do cp -- "$new/$material.rvmat" "$sums/$name/"; done
cp -r -- "$new/source" "$sums/$name/"
(
    cd -- "$sums/$name"
    { find . -type f -printf '%P\0' && { [[ ! -d ../plantkit ]] || find ../plantkit -type f -printf '%p\0'; }; } |
        sort -z | xargs -0 sha256sum -- >"$new/built/SOURCES.sha256"
)

# --- both folders or none -----------------------------------------------------------------------------------------

swap=$(mktemp -d "$plant/.new-models.XXXXXX")
mkdir "$swap/old" "$swap/new"
cp -r -- "$new/source" "$new/built" "$swap/new/"
swapping=1
for folder in source built; do
    [[ ! -e $plant/$folder ]] || mv -- "$plant/$folder" "$swap/old/$folder"
    mv -- "$swap/new/$folder" "$plant/$folder"
done
swapping=''
printf '%s\n' "built ${models[*]} in $plant/built"
