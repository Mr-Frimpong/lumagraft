"""CI diagnostic: compare how the bundled ffmpeg and the system ffmpeg read the
end-to-end test clips left behind by a failed run. Prints stream tags and the
mean difference between the two decodes, per clip."""
import glob, os, struct, subprocess, sys, tempfile

bundled_ffmpeg, bundled_ffprobe = sys.argv[1], sys.argv[2]
clips = sorted(glob.glob(os.path.join(tempfile.gettempdir(), "lumagraft_e2e_*", "*.m*")))
print("clips:", clips)
W, H = 64, 36
def decode(ffmpeg, path, extra):
    vf = f"scale={W}:{H}:flags=area+accurate_rnd+full_chroma_int{extra}"
    out = subprocess.run([ffmpeg, "-v", "error", "-nostdin", "-i", path, "-frames:v", "1", "-vf", vf, "-pix_fmt", "rgb48le", "-f", "rawvideo", "-"], capture_output=True)
    if out.returncode: print(out.stderr.decode()[-500:]); return None
    return struct.unpack(f"<{W*H*3}H", out.stdout[: W * H * 6])
for c in clips:
    print("\n==", os.path.basename(c))
    for name, probe in (("bundled", bundled_ffprobe), ("system", "ffprobe")):
        r = subprocess.run([probe, "-v", "error", "-select_streams", "v:0", "-show_entries",
            "stream=codec_name,pix_fmt,color_range,color_space,color_transfer,color_primaries,chroma_location,nb_frames,duration",
            "-of", "compact", c], capture_output=True, text=True)
        print(f"  {name} probe:", r.stdout.strip(), r.stderr.strip()[-200:])
    for label, extra in (("tagged bt709/tv", ":in_color_matrix=bt709:in_range=tv:out_range=pc"), ("untagged", "")):
        a, b = decode(bundled_ffmpeg, c, extra), decode("ffmpeg", c, extra)
        if a and b:
            d = sum(abs(x - y) for x, y in zip(a, b)) / len(a) / 65535
            print(f"  {label}: mean |bundled - system| = {d:.5f}  (first pixel bundled {a[:3]} system {b[:3]})")

# Lumagraft's own read: -ss before -i, full size, explicit matrix and range.
print("\n== Lumagraft-style reads at t=0.25 compared with the image that was encoded")
def read_ppm(path):
    data = open(path, "rb").read()
    parts = data.split(b"\n", 3)
    w, h = map(int, parts[1].split())
    px = parts[3]
    return w, h, struct.unpack(f">{w*h*3}H", px[: w * h * 6])
for c in clips:
    if not os.path.exists(c + ".ppm") or not c.endswith((".mov", ".mp4")):
        continue
    w, h, truth = read_ppm(c + ".ppm")
    vf = f"scale={w}:{h}:flags=area+accurate_rnd+full_chroma_int:in_color_matrix=bt709:in_range=tv:out_range=pc"
    for name, ff in (("bundled", bundled_ffmpeg), ("system", "ffmpeg")):
        for ss in (None, "0.250"):
            cmd = [ff, "-v", "error", "-nostdin"] + (["-ss", ss] if ss else []) + ["-i", c, "-frames:v", "1", "-vf", vf, "-pix_fmt", "rgb48le", "-f", "rawvideo", "-"]
            out = subprocess.run(cmd, capture_output=True)
            n = len(out.stdout) // 2
            if n < w * h * 3:
                print(f"  {os.path.basename(c)} {name} ss={ss}: only {len(out.stdout)} bytes; {out.stderr.decode()[-300:]}")
                continue
            got = struct.unpack(f"<{w*h*3}H", out.stdout[: w * h * 6])
            d = sum(abs(a - b) for a, b in zip(got, truth)) / len(truth) / 65535
            print(f"  {os.path.basename(c)} {name} ss={ss}: bytes={len(out.stdout)} mean |decoded - encoded| = {d:.5f}")

print("\n== Filter variants on the 8-bit H.264 clip (bundled ffmpeg)")
for c in clips:
    if not c.endswith(".mp4") or not os.path.exists(c + ".ppm"):
        continue
    w, h, truth = read_ppm(c + ".ppm")
    base = "flags=area+accurate_rnd+full_chroma_int:in_color_matrix=bt709:in_range=tv:out_range=pc"
    variants = {
        "current": f"scale={w}:{h}:{base}",
        "no accurate_rnd": f"scale={w}:{h}:flags=area+full_chroma_int:in_color_matrix=bt709:in_range=tv:out_range=pc",
        "no full_chroma_int": f"scale={w}:{h}:flags=area+accurate_rnd:in_color_matrix=bt709:in_range=tv:out_range=pc",
        "bicubic": f"scale={w}:{h}:flags=bicubic+accurate_rnd+full_chroma_int:in_color_matrix=bt709:in_range=tv:out_range=pc",
        "via yuv444p16": f"format=yuv444p16le,scale={w}:{h}:{base}",
        "via yuv444p10": f"format=yuv444p10le,scale={w}:{h}:{base}",
        "via yuv422p10": f"format=yuv422p10le,scale={w}:{h}:{base}",
        "to gbrp16": f"scale={w}:{h}:{base},format=gbrp16le",
    }
    for label, vf in variants.items():
        for name, ff in (("bundled", bundled_ffmpeg), ("system", "ffmpeg")):
            pix = "gbrp16le" if label == "to gbrp16" else "rgb48le"
            out = subprocess.run([ff, "-v", "error", "-nostdin", "-i", c, "-frames:v", "1", "-vf", vf, "-pix_fmt", pix, "-f", "rawvideo", "-"], capture_output=True)
            if len(out.stdout) < w * h * 6:
                print(f"  {label:<20} {name}: failed {out.stderr.decode()[-200:]}"); continue
            got = struct.unpack(f"<{w*h*3}H", out.stdout[: w * h * 6])
            if pix == "gbrp16le":  # planar G, B, R
                n = w * h
                got = [v for i in range(n) for v in (got[2 * n + i], got[i], got[n + i])]
            d = sum(abs(a - b) for a, b in zip(got, truth)) / len(truth) / 65535
            print(f"  {label:<20} {name}: mean |decoded - encoded| = {d:.5f}")
