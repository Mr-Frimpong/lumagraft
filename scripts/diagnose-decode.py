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
