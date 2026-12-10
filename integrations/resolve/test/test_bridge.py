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
    def SetCDL(self, cdl):
        v = self.versions[self.current]
        i = cdl["NodeIndex"]
        if not 1 <= i <= len(v.get("nodes", [])):
            return False
        v["nodes"][i - 1]["cdl"] = dict(cdl)
        return True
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


    def cube(self, name):
        p = os.path.join(self.tmp, name)
        open(p, "w").write("LUT_3D_SIZE 2\n")
        return p

    def test_editable_nodes_from_saved_template(self):
        bridge = os.environ["LUMAGRAFT_BRIDGE_DIR"]
        # Save a template from a clip with 9 unlabelled nodes, one labelled by the user.
        hero = Item("A001", self.media)
        hero.versions["Version 1"]["nodes"] = [{"lut": None, "label": ""} for _ in range(9)]
        hero.versions["Version 1"]["nodes"][3]["label"] = "Sky window"
        run_bridge(Resolve([hero]), "template")
        labels = open(os.path.join(bridge, "node-template.drx")).read().splitlines()
        self.assertEqual(labels, ["Camera to ACEScct (CST)", "Exposure + White Balance", "Contrast + Saturation", "Sky window",
                                  "Diffusion + Halation", "Haze + Flare", "Curves", "Look", "Output (Rec.709)"])
        self.assertNotIn("two LUTs", open(os.path.join(bridge, "template-result.txt")).read())
        grade = os.path.join(self.tmp, "m.lgrade")
        with open(grade, "w") as f:
            f.write("# g\n")
            f.write("cst\tlut\t%s\nlook\tlut\t%s\noutput\tlut\t%s\n" % (self.cube("m_cst.cube"), self.cube("m_look.cube"), self.cube("m_output.cube")))
            f.write("balance\tcdl\t1 1 1\t0.02 0 -0.03\t1 1 1\t1.0\n")
            f.write("contrast\tcdl\t1.2 1.2 1.2\t-0.08 -0.08 -0.07\t0.95 0.95 0.95\t1.1\n")
        b = Item("B002", "b", selected=True)
        self.job(["*\t" + self.lut + "\t" + self.cube("bal.cube") + "\t" + self.cube("look.cube") + "\t" + grade])
        run_bridge(Resolve([b]), "apply")
        nodes = b.versions["Lumagraft"]["nodes"]
        self.assertEqual(len(nodes), 9)
        self.assertTrue(nodes[0]["lut"].endswith("m_cst.cube") and nodes[0]["lut"].startswith(self.lutroot))
        self.assertEqual(nodes[1]["cdl"]["Offset"], "0.02 0 -0.03")
        self.assertEqual(nodes[2]["cdl"]["Slope"], "1.2 1.2 1.2")
        self.assertAlmostEqual(nodes[2]["cdl"]["Saturation"], 1.1)
        self.assertTrue(nodes[7]["lut"].endswith("m_look.cube"))
        self.assertTrue(nodes[8]["lut"].endswith("m_output.cube"))
        self.assertTrue(all(n["lut"] is None and "cdl" not in n for n in nodes[3:7]), "creative nodes left empty")
        self.assertIn("editable nodes", open(os.path.join(bridge, "result.txt")).read())

    def test_older_template_gets_two_luts(self):
        bridge = os.environ["LUMAGRAFT_BRIDGE_DIR"]
        with open(os.path.join(bridge, "node-template.drx"), "w") as f:
            f.write("\n".join(["Input", "Lumagraft Balance (CST)", "Primaries", "Windows", "Curves", "Lumagraft Look"]))
        grade = os.path.join(self.tmp, "m.lgrade")
        open(grade, "w").write("look\tlut\t%s\n" % self.cube("m_look.cube"))
        b = Item("B002", "b", selected=True)
        self.job(["*\t" + self.lut + "\t" + self.cube("bal.cube") + "\t" + self.cube("look.cube") + "\t" + grade])
        run_bridge(Resolve([b]), "apply")
        nodes = b.versions["Lumagraft"]["nodes"]
        self.assertEqual(len(nodes), 6)
        self.assertTrue(nodes[1]["lut"].endswith("bal.cube"))
        self.assertTrue(nodes[5]["lut"].endswith("look.cube"))
        self.assertIn("node tree", open(os.path.join(bridge, "result.txt")).read())

    def test_halation_goes_on_its_node(self):
        bridge = os.environ["LUMAGRAFT_BRIDGE_DIR"]
        with open(os.path.join(bridge, "node-template.drx"), "w") as f:
            f.write("\n".join(["Camera to ACEScct (CST)", "Exposure + White Balance", "Contrast + Saturation", "Windows",
                               "Diffusion + Halation", "Haze + Flare", "Curves", "Look", "Output (Rec.709)"]))
        grade = os.path.join(self.tmp, "m.lgrade")
        with open(grade, "w") as f:
            f.write("cst\tlut\t%s\nlook\tlut\t%s\noutput\tlut\t%s\n" % (self.cube("m_cst.cube"), self.cube("m_look.cube"), self.cube("m_output.cube")))
            f.write("balance\tcdl\t1 1 1\t0 0 0\t1 1 1\t1.0\ncontrast\tcdl\t1 1 1\t0 0 0\t1 1 1\t1.0\n")
        dctl = os.path.join(self.tmp, "Lumagraft_Halation.dctl")
        open(dctl, "w").write("// dctl\n")
        b = Item("B002", "b", selected=True)
        self.job(["!halation\t" + dctl, "*\t" + self.lut + "\t" + self.cube("bal.cube") + "\t" + self.cube("look.cube") + "\t" + grade])
        run_bridge(Resolve([b]), "apply")
        nodes = b.versions["Lumagraft"]["nodes"]
        self.assertEqual(nodes[4]["lut"], os.path.join(self.lutroot, "Lumagraft", "Lumagraft_Halation.dctl"))
        result = open(os.path.join(bridge, "result.txt")).read()
        self.assertIn("applied 1", result)
        self.assertIn("halation on node 5", result)

    def test_halation_without_template_is_skipped(self):
        dctl = os.path.join(self.tmp, "Lumagraft_Halation.dctl")
        open(dctl, "w").write("// dctl\n")
        a = Item("A001", self.media)
        self.job(["!halation\t" + dctl, self.media + "\t" + self.lut])
        run_bridge(Resolve([a]), "apply")
        result = open(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "result.txt")).read()
        self.assertIn("applied 1", result)
        self.assertIn("halation needs the node template", result)

    def test_small_template_labels(self):
        hero = Item("A001", self.media)
        hero.versions["Version 1"]["nodes"] = [{"lut": None, "label": ""} for _ in range(3)]
        run_bridge(Resolve([hero]), "template")
        bridge = os.environ["LUMAGRAFT_BRIDGE_DIR"]
        self.assertEqual(open(os.path.join(bridge, "node-template.drx")).read().splitlines(), ["Lumagraft Balance", "Node 2", "Look"])
        self.assertIn("9 nodes", open(os.path.join(bridge, "template-result.txt")).read())

    def test_template_needs_more_than_one_node(self):
        run_bridge(Resolve([Item("A001", self.media)]), "template")
        self.assertIn("Alt+S", open(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "template-result.txt")).read())
        self.assertFalse(os.path.exists(os.path.join(os.environ["LUMAGRAFT_BRIDGE_DIR"], "node-template.drx")))


if __name__ == "__main__":
    unittest.main()
