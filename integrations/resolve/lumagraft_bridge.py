"""Lumagraft bridge for DaVinci Resolve.

Puts Lumagraft's LUTs on timeline clips, and hands the selected clips to
Lumagraft for shot matching. Works offline; it only reads and writes files in
Lumagraft's own folder.

Run it from Workspace > Scripts > Utility > "Lumagraft - Apply Grade" (installed
there by Lumagraft), or let Lumagraft run it with Resolve's own Python when
Preferences > System > General > External scripting is set to Local (Studio).

Job file (written by Lumagraft): one line per LUT, tab separated:
    <media file path or *>  <LUT file path>
"*" means "the selected clips" (or the clip under the playhead if none are selected).
Each graded clip gets a new local colour version named "Lumagraft", so the
clip's existing grade stays in its previous version.
"""

import os
import sys
import time

VERSION_NAME = "Lumagraft"
NODE_LABEL = "Lumagraft"


def bridge_dir():
    if os.environ.get("LUMAGRAFT_BRIDGE_DIR"):
        return os.environ["LUMAGRAFT_BRIDGE_DIR"]
    if sys.platform == "darwin":
        base = os.path.expanduser("~/Library/Application Support")
    elif sys.platform.startswith("win"):
        base = os.environ.get("APPDATA") or os.path.expanduser("~")
    else:
        base = os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")
    return os.path.join(base, "Lumagraft", "resolve-bridge")


def lut_roots():
    """Resolve's LUT folders, most preferred first. SetLUT only accepts LUTs inside one
    (checked in Resolve Studio 21.2: an absolute path elsewhere is refused)."""
    if os.environ.get("LUMAGRAFT_RESOLVE_LUT_ROOT"):
        return [os.environ["LUMAGRAFT_RESOLVE_LUT_ROOT"]]
    if sys.platform == "darwin":
        return ["/Library/Application Support/Blackmagic Design/DaVinci Resolve/LUT"]
    if sys.platform.startswith("win"):
        pd = os.environ.get("PROGRAMDATA") or "C:\\ProgramData"
        return [os.path.join(pd, "Blackmagic Design", "DaVinci Resolve", "Support", "LUT")]
    return [os.path.expanduser("~/.local/share/DaVinciResolve/LUT"), "/opt/resolve/LUT"]


def install_lut(project, lut):
    """Copy a LUT into Resolve's LUT folder (subfolder Lumagraft) and refresh.
    Returns the path Resolve accepts, or raises with a plain message."""
    import shutil
    for root in lut_roots():
        if not os.path.isdir(root):
            continue
        dest_dir = os.path.join(root, "Lumagraft")
        try:
            if not os.path.isdir(dest_dir):
                os.makedirs(dest_dir)
            dest = os.path.join(dest_dir, os.path.basename(lut))
            if norm(dest) != norm(lut):
                shutil.copyfile(lut, dest)
            project.RefreshLUTList()
            return dest
        except (IOError, OSError):
            continue
    raise RuntimeError("could not copy the LUT into Resolve's LUT folder (" + ", ".join(lut_roots()) + "); check its permissions")


def norm(path):
    return os.path.normcase(os.path.realpath(path)) if path else ""


def read_job(path):
    rules = []
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\r\n")
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            if len(parts) >= 2 and parts[1]:
                rules.append((parts[0], parts[1]))
    return rules


def get_resolve():
    r = globals().get("resolve")
    if r:
        return r
    try:
        import DaVinciResolveScript as dvr
        return dvr.scriptapp("Resolve")
    except Exception:
        return None


def video_items(timeline):
    items = []
    for t in range(1, (timeline.GetTrackCount("video") or 0) + 1):
        items.extend(timeline.GetItemListInTrack("video", t) or [])
    return items


def media_path(item):
    try:
        mpi = item.GetMediaPoolItem()
        return mpi.GetClipProperty("File Path") if mpi else ""
    except Exception:
        return ""


def apply_lut(item, lut):
    """New local version, LUT on node 1. `lut` must already be in Resolve's LUT
    folder (see install_lut). Returns an error string or None."""
    try:
        if not item.LoadVersionByName(VERSION_NAME, 0):
            item.AddVersion(VERSION_NAME, 0)
            item.LoadVersionByName(VERSION_NAME, 0)
    except Exception:
        pass  # versions are a convenience; grading still works without them
    graph = item.GetNodeGraph()
    if not graph:
        return "this clip has no colour node graph"
    if not graph.SetLUT(1, lut):
        return "Resolve refused the LUT (check it is a valid .cube)"
    try:
        graph.SetNodeLabel(1, NODE_LABEL)
    except Exception:
        pass
    return None


def apply_job(resolve, rules):
    project = resolve.GetProjectManager().GetCurrentProject()
    timeline = project.GetCurrentTimeline() if project else None
    if not timeline:
        return ["Open a timeline first."], 0
    by_path = {norm(p): lut for p, lut in rules if p != "*"}
    star = [lut for p, lut in rules if p == "*"]
    targets = []
    if star:
        sel = timeline.GetSelectedClips() or []
        if not sel:
            cur = timeline.GetCurrentVideoItem()
            sel = [cur] if cur else []
        targets += [(item, star[0]) for item in sel]
    if by_path:
        for item in video_items(timeline):
            lut = by_path.get(norm(media_path(item)))
            if lut:
                targets.append((item, lut))
    if not targets:
        return ["No clip on this timeline matched. Select the clips, or match clips that are on this timeline."], 0
    log, done = [], 0
    installed = {}
    for item, lut in targets:
        if lut not in installed:
            if not os.path.isfile(lut):
                installed[lut] = RuntimeError("LUT file missing: " + lut)
            else:
                try:
                    installed[lut] = install_lut(project, lut)
                except RuntimeError as e:
                    installed[lut] = e
        where = installed[lut]
        err = str(where) if isinstance(where, Exception) else apply_lut(item, where)
        name = item.GetName() or "clip"
        if err:
            log.append("%s: %s" % (name, err))
        else:
            done += 1
            log.append("%s: %s" % (name, os.path.basename(lut)))
    return log, done


def send_clips(resolve, path):
    """Write the selected clips (or all clips) of the current timeline for shot matching."""
    project = resolve.GetProjectManager().GetCurrentProject()
    timeline = project.GetCurrentTimeline() if project else None
    if not timeline:
        return "Open a timeline first."
    items = timeline.GetSelectedClips() or video_items(timeline)
    fps = timeline.GetSetting("timelineFrameRate") or ""
    lines = ["# Lumagraft clips from Resolve: media path, source start frame, source end frame, timeline fps, clip name"]
    seen = 0
    for item in items:
        p = media_path(item)
        if not p:
            continue
        lines.append("\t".join([p, str(item.GetSourceStartFrame()), str(item.GetSourceEndFrame()), str(fps), item.GetName() or ""]))
        seen += 1
    with open(path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    return "Sent %d clip(s) to Lumagraft." % seen


def main(argv):
    folder = bridge_dir()
    if not os.path.isdir(folder):
        os.makedirs(folder)
    resolve = get_resolve()
    if not resolve:
        print("Lumagraft: could not reach DaVinci Resolve. Run this from Workspace > Scripts, or set External scripting to Local.")
        return 2
    if len(argv) > 1 and argv[1] == "send":
        msg = send_clips(resolve, os.path.join(folder, "clips.tsv"))
        print("Lumagraft: " + msg)
        return 0
    job = argv[1] if len(argv) > 1 else os.path.join(folder, "job.tsv")
    if not os.path.isfile(job):
        print("Lumagraft: nothing to apply. Export from Lumagraft with 'Apply in Resolve' first.")
        return 1
    log, done = apply_job(resolve, read_job(job))
    stamp = time.strftime("%Y-%m-%d %H:%M:%S")
    with open(os.path.join(folder, "result.txt"), "w", encoding="utf-8") as f:
        f.write("%s\napplied %d\n%s\n" % (stamp, done, "\n".join(log)))
    print("Lumagraft: graded %d clip(s)." % done)
    for line in log:
        print("  " + line)
    return 0 if done else 1


def _entry():
    # Menu copies installed by Lumagraft start with LUMAGRAFT_MENU_MODE = "apply" or "send".
    mode = globals().get("LUMAGRAFT_MENU_MODE")
    if mode:
        return main(["lumagraft_bridge"] + (["send"] if mode == "send" else []))
    return main(list(sys.argv) if sys.argv and sys.argv[0] else ["lumagraft_bridge"])


if __name__ == "__main__" or globals().get("resolve") is not None:
    _code = _entry()
    if globals().get("resolve") is None and globals().get("LUMAGRAFT_MENU_MODE") is None:
        sys.exit(_code)
