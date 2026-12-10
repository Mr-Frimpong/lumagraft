"""Tests the bridge's logic against a stand-in for Resolve's API. The calls
themselves were checked against DaVinci Resolve Studio 21.2 on 2026-12-09
(SetLUT needs the LUT inside Resolve's LUT folder; AddVersion keeps the old grade)."""
import os, runpy, sys, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
BRIDGE = os.path.join(HERE, "..", "lumagraft_bridge.py")


class Graph:
    """Nodes live in the item's current version: v["nodes"] = [{"lut", "label"}, ...];
    v["lut"] mirrors node 1 for the older checks."""
    def __init__(self, item):
        self.item = item
    def _v(self):
        v = self.item.versions[self.item.current]
        v.setdefault("nodes", [{"lut": None, "label": ""}])
        return v
    def GetNumNodes(self): return len(self._v()["nodes"])
    def SetLUT(self, i, path):
        if not path.startswith(os.environ["LUMAGRAFT_RESOLVE_LUT_ROOT"]):
            return False  # Resolve's behaviour outside its LUT folder
        v = self._v()
        v["nodes"][i - 1]["lut"] = path
        if i == 1:
            v["lut"] = path
        return True
    def SetNodeLabel(self, i, label):
        v = self._v()
        v["nodes"][i - 1]["label"] = label
        v["label"] = label
        return True
    def GetNodeLabel(self, i): return self._v()["nodes"][i - 1]["label"]
    def ResetAllGrades(self):
        v = self._v()
        v["nodes"] = [{"lut": None, "label": ""}]
        v["lut"] = None
        return True
    def ApplyGradeFromDRX(self, path, mode):
        # Stand-in .drx: one node label per line.
        labels = open(path).read().splitlines()
        self._v()["nodes"] = [{"lut": None, "label": l} for l in labels]
        return True


class Item:
    def __init__(self, name, path, selected=False):
        self.name, self.path, self.selected = name, path, selected
        self.versions = {"Version 1": {"lut": None}}
        self.current = "Version 1"
    def GetName(self): return self.name
    def GetMediaPoolItem(self):
        item = self
        class MPI:
            def GetClipProperty(self, k): return item.path
        return MPI()
    def LoadVersionByName(self, n, t):
        if n in self.versions:
            self.current = n
            return True
        return False
    def AddVersion(self, n, t):
        self.versions[n] = {"lut": None}
        return True
    def GetNodeGraph(self): return Graph(self)
    def GetSourceStartFrame(self): return 10
    def GetSourceEndFrame(self): return 99


class Timeline:
    def __init__(self, items): self.items = items
    def GetTrackCount(self, kind): return 1
    def GetItemListInTrack(self, kind, i): return self.items
    def GetSelectedClips(self): return [i for i in self.items if i.selected]
    def GrabStill(self): return "still"
    def GetCurrentVideoItem(self): return self.items[0]
    def GetSetting(self, k): return "25"


class Resolve:
    def __init__(self, items):
        tl = Timeline(items)
        class Project:
            refreshed = 0
            def GetCurrentTimeline(self): return tl
            def GetGallery(self):
                class Album:
                    def ExportStills(self, stills, folder, prefix, fmt):
                        g = tl.items[0].GetNodeGraph()
                        with open(os.path.join(folder, prefix + "_1.1.1.drx"), "w") as f:
                            f.write("\n".join(g.GetNodeLabel(i) for i in range(1, g.GetNumNodes() + 1)))
                        return True
                    def DeleteStills(self, stills): return True
                class Gallery:
                    def GetCurrentStillAlbum(self): return Album()
                return Gallery()
            def RefreshLUTList(self):
                Project.refreshed += 1
                return True
        self.project = Project()
    def GetProjectManager(self):
        p = self.project
        class PM:
            def GetCurrentProject(self): return p
        return PM()


def run_bridge(resolve, mode):
    return runpy.run_path(BRIDGE, init_globals={"resolve": resolve, "LUMAGRAFT_MENU_MODE": mode}, run_name="lumagraft_menu")


class BridgeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.lutroot = os.path.join(self.tmp, "Resolve LUT")
        os.makedirs(self.lutroot)
        os.environ["LUMAGRAFT_RESOLVE_LUT_ROOT"] = self.lutroot
        os.environ["LUMAGRAFT_BRIDGE_DIR"] = os.path.join(self.tmp, "bridge")
        os.makedirs(os.environ["LUMAGRAFT_BRIDGE_DIR"])
        self.media = os.path.join(self.tmp, "A001.mov")
        open(self.media, "w").close()
        self.lut = os.path.join(self.tmp, "Look.cube")
        open(self.lut, "w").write("LUT_3D_SIZE 2\n")

    def job(self, lines):
        with open(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "job.tsv"), "w") as f:
            f.write("# job\n" + "\n".join(lines) + "\n")

    def test_path_rule_grades_matching_clip_in_new_version(self):
        a, b = Item("A001", self.media), Item("B002", os.path.join(self.tmp, "B002.mov"))
        self.job([self.media + "\t" + self.lut])
        r = Resolve([a, b])
        run_bridge(r, "apply")
        self.assertEqual(a.current, "Lumagraft")
        self.assertIsNone(a.versions["Version 1"]["lut"], "the old grade must stay untouched")
        self.assertTrue(a.versions["Lumagraft"]["lut"].startswith(os.path.join(self.lutroot, "Lumagraft")))
        self.assertTrue(os.path.isfile(os.path.join(self.lutroot, "Lumagraft", "Look.cube")))
        self.assertEqual(b.versions, {"Version 1": {"lut": None}}, "other clips are not touched")
        result = open(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "result.txt")).read()
        self.assertIn("applied 1", result)

    def test_star_rule_uses_selection_then_playhead(self):
        a, b = Item("A001", self.media), Item("B002", "x", selected=True)
        self.job(["*\t" + self.lut])
        run_bridge(Resolve([a, b]), "apply")
        self.assertIn("Lumagraft", b.versions)
        self.assertNotIn("Lumagraft", a.versions)
        c = Item("C003", "y")
        run_bridge(Resolve([c]), "apply")
        self.assertIn("Lumagraft", c.versions, "no selection: the clip under the playhead")

    def test_missing_lut_is_reported_not_crashed(self):
        a = Item("A001", self.media)
        self.job([self.media + "\t" + os.path.join(self.tmp, "gone.cube")])
        run_bridge(Resolve([a]), "apply")
        result = open(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "result.txt")).read()
        self.assertIn("applied 0", result)
        self.assertIn("missing", result)

    def test_send_writes_clip_list(self):
        run_bridge(Resolve([Item("A001", self.media, selected=True), Item("B002", "z")]), "send")
        text = open(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "clips.tsv")).read().splitlines()
        self.assertEqual(text[1].split("\t"), [self.media, "10", "99", "25", "A001"])
        self.assertEqual(len(text), 2, "only the selected clip")


    def test_node_tree_from_saved_template(self):
        bridge = os.environ["LUMAGRAFT_BRIDGE_DIR"]
        # Save a template from a clip with 8 unlabelled nodes, one labelled by the user.
        hero = Item("A001", self.media)
        hero.versions["Version 1"]["nodes"] = [{"lut": None, "label": ""} for _ in range(8)]
        hero.versions["Version 1"]["nodes"][3]["label"] = "Sky window"
        run_bridge(Resolve([hero]), "template")
        self.assertTrue(os.path.isfile(os.path.join(bridge, "node-template.drx")))
        labels = open(os.path.join(bridge, "node-template.drx")).read().splitlines()
        self.assertEqual(labels[1], "Lumagraft Balance (CST)")
        self.assertEqual(labels[3], "Sky window", "the user's own labels are kept")
        self.assertEqual(labels[7], "Lumagraft Look")
        # Apply with split LUTs: balance and look land on their nodes.
        bal = os.path.join(self.tmp, "bal.cube"); open(bal, "w").write("LUT_3D_SIZE 2\n")
        look = os.path.join(self.tmp, "look.cube"); open(look, "w").write("LUT_3D_SIZE 2\n")
        b = Item("B002", "b", selected=True)
        self.job(["*\t" + self.lut + "\t" + bal + "\t" + look])
        run_bridge(Resolve([b]), "apply")
        nodes = b.versions["Lumagraft"]["nodes"]
        self.assertEqual(len(nodes), 8)
        self.assertTrue(nodes[1]["lut"].endswith("bal.cube"))
        self.assertTrue(nodes[7]["lut"].endswith("look.cube"))
        self.assertTrue(all(n["lut"] is None for i, n in enumerate(nodes) if i not in (1, 7)), "creative nodes left empty")
        self.assertIn("node tree", open(os.path.join(bridge, "result.txt")).read())

    def test_template_needs_more_than_one_node(self):
        run_bridge(Resolve([Item("A001", self.media)]), "template")
        self.assertIn("Alt+S", open(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "template-result.txt")).read())
        self.assertFalse(os.path.exists(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "node-template.drx")))


if __name__ == "__main__":
    unittest.main()
