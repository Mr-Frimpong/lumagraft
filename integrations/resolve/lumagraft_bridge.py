"""Lumagraft bridge for DaVinci Resolve.

Puts Lumagraft's LUTs on timeline clips, and hands the selected clips to
Lumagraft for shot matching. Works offline; it only reads and writes files in
Lumagraft's own folder.

Run it from Workspace > Scripts > Utility > "Lumagraft - Apply Grade" (installed
there by Lumagraft), or let Lumagraft run it with Resolve's own Python when
Preferences > System > General > External scripting is set to Local (Studio).

Job file (written by Lumagraft): one line per clip, tab separated:
    <media file path or *>  <LUT>  [<balance LUT>  <look LUT>  [<node grade>]]
"*" means "the selected clips" (or the clip under the playhead if none are selected).
<LUT> does everything in one node. The optional pair splits it: the balance LUT
(camera, exposure and white balance) and the look LUT. The node grade (.lgrade)
is the same grade as editable nodes: one line per role (cst, balance, contrast,
look, output), then "lut <path>" or "cdl <slope> <offset> <power> <saturation>".

Each graded clip gets a new local colour version named "Lumagraft", so the
clip's existing grade stays in its previous version.

Node tree: if a node template has been saved ("Lumagraft - Save Node Template",
a PowerGrade .drx in Lumagraft's folder), each clip gets that tree first. When it
has a node for each role (found by label: "Camera to ACEScct (CST)", "Exposure +
White Balance", "Contrast + Saturation", "Look", "Output"), the match goes in as
editable nodes: LUTs for the colour-space steps and the look, ASC CDL values on
the wheels for exposure, white balance, contrast and saturation. With an older
template it falls back to two LUTs (the node labelled "Balance" or "CST", and
"Look" or "LUT"). Every other node is left as it is in the template, for your own
work: windows, diffusion, halation, haze, curves. Resolve's scripting cannot add
nodes, which is why the tree comes from a template you make once.
"""

import os
import sys
import time

VERSION_NAME = "Lumagraft"
NODE_LABEL = "Lumagraft"
TEMPLATE = "node-template.drx"
# Labels given to unlabelled nodes when a template is saved: a common ACEScct
# finishing order. Lumagraft fills the five roles; the rest are yours.
PLAN = ["Camera to ACEScct (CST)", "Exposure + White Balance", "Contrast + Saturation", "Windows",
        "Diffusion + Halation", "Haze + Flare", "Curves", "Look", "Output (Rec.709)"]
CREATIVE = PLAN[3:7]
# How Lumagraft finds each role's node: words in its label.
ROLES = [("cst", ("cst", "camera to", "input")), ("balance", ("exposure", "white balance", "balance")),
         ("contrast", ("contrast", "saturation")), ("look", ("look",)), ("output", ("output", "display"))]
# Optional: the node that gets Lumagraft's halation DCTL when the job asks for it.
HALATION_WORDS = ("halation", "diffusion")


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
            if parts[0].startswith("!"):
                continue  # job options, see read_options
            if len(parts) >= 2 and parts[1]:
                split = (parts[2], parts[3]) if len(parts) >= 4 and parts[2] and parts[3] else None
                grade = parts[4] if len(parts) >= 5 and parts[4] else None
                rules.append((parts[0], parts[1], split, grade))
    return rules


def read_options(path):
    """Job options: lines "!name<TAB>value", e.g. "!halation<TAB>/path/Lumagraft_Halation.dctl"."""
    opts = {}
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\r\n").split("\t")
            if parts[0].startswith("!") and len(parts) >= 2:
                opts[parts[0][1:]] = parts[1]
    return opts


def add_halation(item, dctl):
    """Put the halation DCTL on the node labelled Halation/Diffusion. Returns a note."""
    graph = item.GetNodeGraph()
    n = (graph.GetNumNodes() or 0) if graph else 0
    at = find_node(graph, n, HALATION_WORDS, None) if n else None
    if not at:
        return "no Halation node in this tree, halation skipped"
    if not graph.SetLUT(at, dctl):
        return "Resolve refused the halation DCTL"
    return "halation on node %d" % at


def read_grade(path):
    """A .lgrade file: {role: ("lut", path) or ("cdl", slope, offset, power, saturation)}."""
    grade = {}
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\r\n").split("\t")
            if len(parts) >= 3 and not parts[0].startswith("#"):
                grade[parts[0]] = tuple(parts[1:])
    return grade


def plan_labels(n):
    """Labels for an n-node template: the three first roles, creative nodes, look, output."""
    if n < len(ROLES):
        return ["Lumagraft Balance"] + ["Node %d" % i for i in range(2, n)] + ["Look"]
    middle = CREATIVE + ["Node %d" % i for i in range(8, n + 4)]
    return PLAN[:3] + middle[:n - 5] + ["Look", "Output (Rec.709)"]


def template_path():
    p = os.path.join(bridge_dir(), TEMPLATE)
    return p if os.path.isfile(p) else None


def role_nodes(graph, n):
    """{role: node index} when every role has its own node, else None."""
    at = {role: find_node(graph, n, words, None) for role, words in ROLES}
    if None in at.values() or len(set(at.values())) != len(at):
        return None
    return at


def find_node(graph, n, words, default):
    for i in range(1, n + 1):
        try:
            label = (graph.GetNodeLabel(i) or "").lower()
        except Exception:
            label = ""
        if any(w in label for w in words):
            return i
    return default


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


def apply_lut(item, lut, split=None, template=None, grade=None):
    """New local version, then the node template with the match as editable nodes
    (grade), or with the balance and look LUTs on their nodes (split), or else the
    single LUT on node 1. LUTs must already be in Resolve's LUT folder (see
    install_lut); grade LUT entries carry those paths. Returns (error or None, how)."""
    try:
        if not item.LoadVersionByName(VERSION_NAME, 0):
            item.AddVersion(VERSION_NAME, 0)
            item.LoadVersionByName(VERSION_NAME, 0)
    except Exception:
        pass  # versions are a convenience; grading still works without them
    graph = item.GetNodeGraph()
    if not graph:
        return "this clip has no colour node graph", ""
    if template and grade and graph.ApplyGradeFromDRX(template, 0):
        n = graph.GetNumNodes() or 1
        at = role_nodes(graph, n)
        if at:
            ok = True
            for role, entry in grade.items():
                if role not in at:
                    continue
                if entry[0] == "lut":
                    ok = ok and bool(graph.SetLUT(at[role], entry[1]))
                elif entry[0] == "cdl" and len(entry) >= 5:
                    ok = ok and bool(item.SetCDL({"NodeIndex": at[role], "Slope": entry[1], "Offset": entry[2],
                                                  "Power": entry[3], "Saturation": float(entry[4])}))
            if ok:
                return None, "editable nodes: " + ", ".join("%s on %d" % (r, at[r]) for r, _ in ROLES) + " of %d" % n
        graph.ResetAllGrades()
    if template and split:
        if graph.ApplyGradeFromDRX(template, 0):
            n = graph.GetNumNodes() or 1
            if n >= 2:
                look = find_node(graph, n, ("look", "lut"), n)
                bal = find_node(graph, n, ("balance", "cst"), 1 if look != 1 else 2)
                if bal != look and graph.SetLUT(bal, split[0]) and graph.SetLUT(look, split[1]):
                    return None, "node tree: balance on node %d, look on node %d of %d" % (bal, look, n)
        # Template could not be used: fall back to one node.
        graph.ResetAllGrades()
    if not graph.SetLUT(1, lut):
        return "Resolve refused the LUT (check it is a valid .cube)", ""
    try:
        graph.SetNodeLabel(1, NODE_LABEL)
    except Exception:
        pass
    return None, "one node"


def save_template(resolve):
    """Save the current clip's node tree as Lumagraft's template. Unlabelled nodes
    get the labels of the usual finishing order, so Lumagraft knows where its
    balance and look go."""
    project = resolve.GetProjectManager().GetCurrentProject()
    timeline = project.GetCurrentTimeline() if project else None
    item = timeline.GetCurrentVideoItem() if timeline else None
    if not item:
        return "Put the playhead on a clip whose node tree you want to reuse."
    graph = item.GetNodeGraph()
    n = graph.GetNumNodes() if graph else 0
    if n < 2:
        return "This clip has %d node. Add the nodes you want first (press Alt+S 8 times for the full 9-node tree), then run this again." % n
    labels = plan_labels(n)
    for i in range(1, n + 1):
        if not (graph.GetNodeLabel(i) or ""):
            graph.SetNodeLabel(i, labels[i - 1])
    gallery = project.GetGallery()
    album = gallery.GetCurrentStillAlbum() if gallery else None
    still = timeline.GrabStill()
    if not album or not still:
        return "Resolve did not grab a still (open the Color page once and try again)."
    folder = bridge_dir()
    before = set(os.listdir(folder))
    ok = album.ExportStills([still], folder, "lumagraft-template", "drx")
    album.DeleteStills([still])
    made = [f for f in os.listdir(folder) if f not in before and f.lower().endswith(".drx")]
    if not ok or not made:
        return "Resolve did not export the template."
    dest = os.path.join(folder, TEMPLATE)
    if os.path.exists(dest):
        os.remove(dest)
    os.rename(os.path.join(folder, made[0]), dest)
    for f in made[1:]:
        try:
            os.remove(os.path.join(folder, f))
        except OSError:
            pass
    labels = [graph.GetNodeLabel(i) or "" for i in range(1, n + 1)]
    note = "" if role_nodes(graph, n) else " It has no node for each of Lumagraft's steps, so the match goes in as two LUTs; with 9 nodes it goes in as editable nodes."
    return "Saved a %d-node template: %s.%s" % (n, ", ".join(labels), note)


def apply_job(resolve, rules, options=None):
    project = resolve.GetProjectManager().GetCurrentProject()
    timeline = project.GetCurrentTimeline() if project else None
    if not timeline:
        return ["Open a timeline first."], 0
    by_path = {norm(p): (lut, split, grade) for p, lut, split, grade in rules if p != "*"}
    star = [(lut, split, grade) for p, lut, split, grade in rules if p == "*"]
    targets = []
    if star:
        sel = timeline.GetSelectedClips() or []
        if not sel:
            cur = timeline.GetCurrentVideoItem()
            sel = [cur] if cur else []
        targets += [(item, star[0]) for item in sel]
    if by_path:
        for item in video_items(timeline):
            rule = by_path.get(norm(media_path(item)))
            if rule:
                targets.append((item, rule))
    if not targets:
        return ["No clip on this timeline matched. Select the clips, or match clips that are on this timeline."], 0
    log, done = [], 0
    installed = {}
    template = template_path()

    def place(lut):
        if lut not in installed:
            if not os.path.isfile(lut):
                installed[lut] = RuntimeError("LUT file missing: " + lut)
            else:
                try:
                    installed[lut] = install_lut(project, lut)
                except RuntimeError as e:
                    installed[lut] = e
        return installed[lut]

    grades = {}

    def load_grade(path):
        """The grade with its LUTs placed in Resolve's LUT folder, or None."""
        if path not in grades:
            g = None
            try:
                g = read_grade(path)
                for role, entry in list(g.items()):
                    if entry[0] == "lut":
                        where = place(entry[1])
                        if isinstance(where, Exception):
                            g = None
                            break
                        g[role] = ("lut", where)
            except (IOError, OSError):
                g = None
            grades[path] = g
        return grades[path]

    halation = None
    if options and options.get("halation"):
        if template:
            halation = place(options["halation"])
            if isinstance(halation, Exception):
                log.append("halation: %s" % halation)
                halation = None
        else:
            log.append("halation needs the node template (Save Node Template in Resolve first), skipped")

    for item, (lut, split, grade_path) in targets:
        where = place(lut)
        name = item.GetName() or "clip"
        if isinstance(where, Exception):
            log.append("%s: %s" % (name, where))
            continue
        pair = None
        if template and split:
            a, b = place(split[0]), place(split[1])
            if not isinstance(a, Exception) and not isinstance(b, Exception):
                pair = (a, b)
        grade = load_grade(grade_path) if template and grade_path else None
        err, how = apply_lut(item, where, pair, template, grade)
        if err:
            log.append("%s: %s" % (name, err))
        else:
            done += 1
            if halation and how != "one node":
                how += "; " + add_halation(item, halation)
            log.append("%s: %s (%s)" % (name, os.path.basename(lut), how))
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
    if len(argv) > 1 and argv[1] == "template":
        msg = save_template(resolve)
        print("Lumagraft: " + msg)
        with open(os.path.join(folder, "template-result.txt"), "w", encoding="utf-8") as f:
            f.write(msg + "\n")
        return 0 if msg.startswith("Saved") else 1
    if len(argv) > 1 and argv[1] == "send":
        msg = send_clips(resolve, os.path.join(folder, "clips.tsv"))
        print("Lumagraft: " + msg)
        return 0
    job = argv[1] if len(argv) > 1 else os.path.join(folder, "job.tsv")
    if not os.path.isfile(job):
        print("Lumagraft: nothing to apply. Export from Lumagraft with 'Apply in Resolve' first.")
        return 1
    log, done = apply_job(resolve, read_job(job), read_options(job))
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
        return main(["lumagraft_bridge"] + ([mode] if mode in ("send", "template") else []))
    return main(list(sys.argv) if sys.argv and sys.argv[0] else ["lumagraft_bridge"])


if __name__ == "__main__" or globals().get("resolve") is not None:
    _code = _entry()
    if globals().get("resolve") is None and globals().get("LUMAGRAFT_MENU_MODE") is None:
        sys.exit(_code)
