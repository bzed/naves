#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Moves the camera of the NavesCam helper mod through the sites and photographs each one.

Called by run.sh once the client is connected; it does not start or stop anything. For each site of
sites.json the server teleports the player (nc_site.txt in the server's profile folder) and the client
puts its static camera (nc_cam.txt in the client's profile folder) first at eye level, then overhead.
Every command carries a number that the mod repeats in its acknowledgement file. Each shot is the whole
game window (SHOT_SIZE, the size run.sh read from the player's DayZ.cfg) scaled down to 1280 px wide.

usage: drive.py <sites.json> <out dir> <server profile> <client profile> <client state> [site id ...]
"""
import json
import math
import os
import subprocess
import sys
import time

EYE_M = 1.7  # camera height above the road surface for the eye-level shot
EYE_PITCH_DEG = -2.0  # how far down the eye-level shot looks unless the site asks for its own pitch
TOP_M = 22.0  # and for the overhead shot, which looks 45 degrees down from as far back
BACK_M = 12.0  # distance before the site for the eye-level shot
BRIDGE_BACK_M = 30.0
MAX_OFFSET_M = 0.5  # how far the camera may be from the asked position before the run says so
SHOT_WIDTH = 1280  # the shots are scaled down to this width, the size of the sheets' cells
DEFAULT_SIZE = (1280, 720)  # the game window when the run has no SHOT_SIZE to pass on
SHEET = 6  # sites per contact sheet
ACK_TIMEOUT_S = 40  # how long a later acknowledgement may take
FIRST_ACK_TIMEOUT_S = 240  # and the first one: a cold or a dry map still loads its sound sets


def write(path, text):
    tmp = path + ".tmp"
    with open(tmp, "w") as f:
        f.write(text + "\n")
    os.replace(tmp, path)


def shot_size(env):
    """The size of the game window in pixels from SHOT_SIZE, DEFAULT_SIZE (1280x720) when it is unset.

    The client draws its window at the size in the player's DayZ.cfg, whatever the headless output is, so
    run.sh reads the size there and passes it on; a region of the wrong size photographs the window's
    top-left corner instead of the game.
    Raises ValueError for a value that is not <width>x<height> of positive whole pixels.
    """
    text = env.get("SHOT_SIZE", "").strip()
    if not text:
        return DEFAULT_SIZE
    parts = text.lower().split("x")
    try:
        if len(parts) != 2:
            raise ValueError
        w, h = int(parts[0]), int(parts[1])
    except ValueError:
        raise ValueError(f"SHOT_SIZE must be <width>x<height> in pixels, not {text!r}") from None
    if w <= 0 or h <= 0:
        raise ValueError(f"SHOT_SIZE must be positive, not {text!r}")
    return (w, h)


def ack_timeout(env):
    """The timeout of the run's first acknowledgement in seconds: NAVES_ACK_TIMEOUT, else
    FIRST_ACK_TIMEOUT_S (240).

    A map whose world class is Sakhal or Nasdara needs much longer to get going than Livonia's: the client was
    still loading sound sets after 40 s, and the run gave up before the mission polled. Every later
    acknowledgement has the client up and the world streamed in, and keeps ACK_TIMEOUT_S.
    Raises ValueError for a value that is not a positive whole number of seconds.
    """
    text = env.get("NAVES_ACK_TIMEOUT", "").strip()
    if not text:
        return FIRST_ACK_TIMEOUT_S
    try:
        timeout = int(text)
    except ValueError:
        raise ValueError(f"NAVES_ACK_TIMEOUT must be whole seconds, not {text!r}") from None
    if timeout <= 0:
        raise ValueError(f"NAVES_ACK_TIMEOUT must be positive, not {text!r}")
    return timeout


def grim_args(env):
    """The grim arguments before the file name: the region to photograph and the scale down to SHOT_WIDTH.

    The region is the whole game window from SHOT_SIZE, or SHOT_CROP when the run sets one; the scale is
    left out when the region is no wider than the shots should be.
    """
    crop = env.get("SHOT_CROP", "").strip()
    if crop:
        region = crop
        try:
            width = int(region.split()[-1].lower().split("x")[0])
        except (IndexError, ValueError):
            raise ValueError(f"SHOT_CROP must be <x>,<y> <width>x<height>, not {crop!r}") from None
    else:
        w, h = shot_size(env)
        region = f"0,0 {w}x{h}"
        width = w
    args = ["-g", region]
    factor = SHOT_WIDTH / width if width > 0 else 1.0
    if factor < 1:
        args += ["-s", f"{factor:.4f}".rstrip("0").rstrip(".")]
    return args


def eye_pitch(site):
    """The pitch in degrees of a site's eye-level shot: its own ``pitch_deg`` or EYE_PITCH_DEG (-2.0).

    A site that needs another view than the default (looking down onto a deck, up at a bridge's underside)
    asks for it here.
    Raises ValueError for a ``pitch_deg`` that is not a number, naming the site, so that a typo never
    silently gives another angle.
    """
    pitch = site.get("pitch_deg", EYE_PITCH_DEG)
    if isinstance(pitch, bool) or not isinstance(pitch, (int, float)):
        raise ValueError(f"site {site['id']}: pitch_deg must be a number of degrees, not {pitch!r}")
    return pitch


def camera_position(text):
    """The position the probe's ``cam x y z`` line reports, or None without one.

    The helper mod writes ``cam none`` when it has no camera.
    """
    for line in text.splitlines():
        parts = line.split()
        if len(parts) >= 4 and parts[0] == "cam":
            try:
                return tuple(float(v) for v in parts[1:4])
            except ValueError:
                return None
    return None


def camera_offset(text):
    """Distance in metres between the asked camera position and the one the camera reports, or None.

    The helper mod writes both to nc_client.txt (``<seq> asked x y z yaw pitch`` and
    ``cam x y z ori ...``). A shot of nothing but sky means something else when the camera is not
    where the site asked for it, and without this the shots cannot tell the two apart.
    """
    asked = None
    for line in text.splitlines():
        parts = line.split()
        if len(parts) >= 5 and parts[1] == "asked":
            asked = [float(v) for v in parts[2:5]]
    cam = camera_position(text)
    if asked is None or cam is None:
        return None
    return math.dist(asked, cam)


def player_position(text):
    """The position of the player as this client sees it from the probe's ``player x y z`` line, or None.

    The helper mod writes ``player none`` when this client has no player. The distance between that
    position and the camera's tells a camera that is somewhere else from a world that is not there.
    """
    for line in text.splitlines():
        parts = line.split()
        if parts[:1] == ["player"]:
            if len(parts) != 4:
                return None
            try:
                return tuple(float(v) for v in parts[1:4])
            except ValueError:
                return None
    return None


def camera_view(text):
    """The camera's near plane in metres and its FOV from the probe's ``view`` line, or None.

    The helper mod writes ``view near <m> fov <radians>``: a shot of nothing but sky says something else
    when the near plane clips the world away than when the camera missed.
    """
    for line in text.splitlines():
        parts = line.split()
        if len(parts) == 5 and parts[0] == "view" and parts[1] == "near" and parts[3] == "fov":
            try:
                return {"near": float(parts[2]), "fov": float(parts[4])}
            except ValueError:
                return None
    return None


def kept_text(folder, name):
    """The text of the probe that keep_probe kept as <name>.txt, or the empty string without one."""
    try:
        with open(os.path.join(folder, name + ".txt")) as f:
            return f.read()
    except OSError:
        return ""


def keep_probe(client_prof, folder, name):
    """Copy the client's probe of the last camera move next to its shot and return the offset."""
    try:
        with open(os.path.join(client_prof, "nc_client.txt")) as f:
            text = f.read()
    except OSError:
        return None
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, name + ".txt"), "w") as f:
        f.write(text)
    return camera_offset(text)


def wait_ack(path, seq, timeout=ACK_TIMEOUT_S):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            with open(path) as f:
                line = f.read().strip()
            if line.split()[0] == str(seq):
                return line
        except (OSError, IndexError):
            pass
        time.sleep(0.3)
    return None


def main():
    sites_file, out, server_prof, client_prof, state, *ids = sys.argv[1:]
    try:
        grim = grim_args(os.environ)
        first_ack = ack_timeout(os.environ)
    except ValueError as e:
        sys.exit(f"error: {e}")
    with open(sites_file) as f:
        sites = json.load(f)
    wanted = {int(i) for i in ids}
    sites = [s for s in sites if not wanted or s["id"] in wanted]
    try:
        eye_pitches = {s["id"]: eye_pitch(s) for s in sites}
    except ValueError as e:
        sys.exit(f"error: {e}")
    shots = os.path.join(out, "shots")
    os.makedirs(shots, exist_ok=True)
    with open(os.path.join(state, "wayland-display")) as f:
        display = f.read().strip()
    env = dict(os.environ, WAYLAND_DISPLAY=display)
    seq = int(time.time()) % 100000 * 10
    first = True
    rows = []
    for s in sites:
        back = BRIDGE_BACK_M if s["category"].startswith("bridge") else BACK_M
        yaw = s["yaw_deg"]
        fx, fz = math.sin(math.radians(yaw)), math.cos(math.radians(yaw))
        # the player stands 4 m behind the camera, which keeps the area around the site loaded
        seq += 1
        write(os.path.join(server_prof, "nc_site.txt"),
              f"{seq} {s['x'] - fx * (back + 4):.1f} {s['z'] - fz * (back + 4):.1f}")
        if wait_ack(os.path.join(server_prof, "nc_site_ack.txt"), seq, timeout=first_ack) is None:
            sys.exit(f"site {s['id']}: the server did not acknowledge the teleport")
        name = f"{s['id']:02d}-{s['category']}"
        probes = os.path.join(out, "probes")
        files = []
        for kind, dy, bk, pitch in (("eye", EYE_M, back, eye_pitches[s["id"]]),
                                    ("top", TOP_M, TOP_M, None)):
            if pitch is None:
                pitch = -math.degrees(math.atan2(dy, bk))
            seq += 1
            command = (f"{seq} 1 {s['x'] - fx * bk:.1f} {s['z'] - fz * bk:.1f} {dy} "
                       f"{yaw:.1f} {pitch:.1f} 1.0")
            write(os.path.join(client_prof, "nc_cam.txt"), command)
            # the first camera move of the run is the one a cold or a dry map makes it wait for
            if wait_ack(os.path.join(client_prof, "nc_ack.txt"), seq,
                        timeout=first_ack if first else ACK_TIMEOUT_S) is None:
                sys.exit(f"site {s['id']}: the client did not acknowledge the camera")
            # the world around a new position streams in; the first one takes longest
            time.sleep((25 if first else 9) if kind == "eye" else 4)
            first = False
            file = f"{name}-{kind}.png"
            subprocess.run(["grim", *grim, os.path.join(shots, file)], env=env, check=True)
            files.append(file)
            offset = keep_probe(client_prof, probes, f"{name}-{kind}")
            text = kept_text(probes, f"{name}-{kind}")
            view = camera_view(text)
            if view is not None:
                print(f"site {s['id']} {kind}: near plane {view['near']:.2f} m, "
                      f"fov {view['fov']:.1f}", flush=True)
            if offset is None:
                print(f"site {s['id']} {kind}: the client wrote no probe", flush=True)
            elif offset > MAX_OFFSET_M:
                print(f"site {s['id']} {kind}: the camera is {offset:.1f} m from the asked position",
                      flush=True)
            player, cam = player_position(text), camera_position(text)
            if player is not None and cam is not None:
                print(f"site {s['id']} {kind}: player {math.dist(player, cam):.1f} m from the camera",
                      flush=True)
        print(f"site {s['id']} {s['category']}: {', '.join(files)}", flush=True)
        rows.append((s, files))
    seq += 1
    write(os.path.join(client_prof, "nc_cam.txt"), f"{seq} 0 0 0 0 0 0 0")
    index(out, rows)
    sheets(out, shots, rows)


def index_text(rows):
    """The text of index.md for rows of (site, [shot file names])."""
    lines = [
        "# In-game road check",
        "",
        "`eye`: 1.7 m above the road, looking along the site's direction. `top`: 22 m up, 45 degrees down.",
        "Positions are map metres (x east, z north); the yaw is degrees clockwise from north.",
        "",
        "| id | category | x | z | yaw | numbers | note | shots |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for s, files in rows:
        numbers = "; ".join(f"{k}={v}" for k, v in sorted(s["numbers"].items()))
        shots = "<br>".join(f"shots/{f}" for f in files)
        note = s["note"].replace("|", "/")
        lines.append(f"| {s['id']} | {s['category']} | {s['x']} | {s['z']} | {s['yaw_deg']} "
                     f"| {numbers} | {note} | {shots} |")
    return "\n".join(lines) + "\n"


def index(out, rows):
    with open(os.path.join(out, "index.md"), "w") as f:
        f.write(index_text(rows))


def sheet_groups(rows):
    """The shot file names of each contact sheet: SHEET sites each, in site order."""
    return [[f for _, fs in rows[n:n + SHEET] for f in fs] for n in range(0, len(rows), SHEET)]


def sheets(out, shots, rows):
    for n, files in enumerate(sheet_groups(rows), start=1):
        target = os.path.join(out, f"sheet{n}.png")
        subprocess.run(["montage", "-tile", "2x", "-geometry", "640x344+4+4", "-set", "label", "%t",
                        *[os.path.join(shots, f) for f in files], target], check=True)


if __name__ == "__main__":
    main()
